#include "../channel.h"
#include "../controls.h"
#include "../signin.h"
#include <optional>

#include <QtCore/QDir>
#include <QtCore/QJsonArray>
#include <QtCore/QJsonDocument>
#include <QtCore/QTemporaryDir>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QPushButton>

int main(int argc, char **argv) {
	QTemporaryDir profile;
	if (!profile.isValid()) {
		return 1;
	}
	qputenv("XDG_DATA_HOME", profile.path().toUtf8());
	qputenv("LOCALAPPDATA", profile.path().toUtf8());
	qputenv("APPDATA", profile.path().toUtf8());
	QApplication app(argc, argv);
#ifdef Q_OS_WIN
	// ProjectDirs uses known folders. Never open a developer's real vault.
	if (qgetenv("CI") != "true") {
		return 10;
	}
#endif
	const auto malformed = app.arguments().contains("--expect-failure");

	const qint64 peer = 9007199254740993LL;
	QJsonObject message{ { "peer", peer }, { "text", "Hello" },
		{ "request_id", "1" }, { "status", "pending" }, { "outgoing", true } };
	QJsonObject view{ { "screen", "chat" }, { "own_id", 1 }, { "username", "me" },
		{ "me", "Me" }, { "error", "" }, { "notice", "" }, { "queued", false },
		{ "voice", QJsonValue::Null }, { "expires_at_ms", 1234567890123LL },
		{ "selected", peer }, { "messages", QJsonArray{ message } },
		{ "peers", QJsonArray{ QJsonObject{ { "id", peer }, { "username", "test" },
			{ "display_name", "Test" } } } },
		{ "secret", QJsonObject{ { "enabled", true }, { "card", "" },
			{ "peers", QJsonArray{ peer } }, { "messages", QJsonArray{ message } } } } };
	const auto wire = QJsonDocument(view).toJson(QJsonDocument::Compact);
	const auto decoded = QJsonDocument::fromJson(wire).object();
	if (!Elsewire::validView(decoded) || decoded["selected"].toInteger() != peer) {
		return 2;
	}
	QJsonObject action;
	Elsewire::Controls controls(nullptr, { peer, true }, [&](QJsonObject v) { action = v; });
	controls.refresh(decoded);
	for (auto button : controls.findChildren<QPushButton*>()) {
		if (button->text() == "Listen for calls") {
			button->click();
		}
	}
	if (action["op"] != "listen" || action["contact"] != false
		|| action["peer"].toInteger() != peer) {
		return 11;
	}
	for (auto button : controls.findChildren<QPushButton*>()) {
		if (button->text() == "Retry pending message") {
			button->click();
		}
	}
	if (action["op"] != "secret_retry" || action["request_id"] != "1") {
		return 12;
	}
	// A repeated UUID is valid across scopes or directions only.
	view["messages"] = QJsonArray{ message, message };
	if (Elsewire::validView(view)) {
		return 15;
	}
	auto incoming = message;
	incoming["outgoing"] = false;
	view["messages"] = QJsonArray{ message, incoming };
	if (!Elsewire::validView(view)) {
		return 16;
	}
	view["unchanged"] = true;
	if (Elsewire::validView(view)) {
		return 17;
	}
	view = decoded;
	view["voice"] = QJsonObject{ { "peer", peer }, { "phase", "ringing" },
		{ "muted", false }, { "direct", false } };
	Elsewire::Controls cloud(nullptr, { peer, false }, [&](QJsonObject v) { action = v; });
	cloud.refresh(view);
	for (const auto button : cloud.findChildren<QPushButton*>()) {
		if (button->text() == "Answer" && !button->isHidden()) {
			return 18;
		}
	}
	auto secret = view["secret"].toObject();
	secret["peers"] = QJsonArray{};
	secret["messages"] = QJsonArray{};
	secret["card"] = "synthetic";
	view["secret"] = secret;
	if (Elsewire::validView(view)) {
		return 19;
	}
	view["voice"] = QJsonValue::Null;
	cloud.refresh(view);
	auto card = cloud.findChild<QLineEdit*>();
	card->setText("old card");
	for (const auto check : cloud.findChildren<QCheckBox*>()) {
		if (check->text().startsWith("I verified")) {
			check->setChecked(true);
			card->setText("replacement");
			if (check->isChecked()) {
				return 20;
			}
		}
	}
	view["peers"] = QJsonArray{};
	if (Elsewire::validView(view)) {
		return 3;
	}

	QWidget window;
	window.resize(500, 600);
	window.show();
	Elsewire::SignIn auth(&window, [&](QJsonObject v) { action = v; return true; });
	auth.updateView("unlock", { { "screen", "auth" } });
	auth.findChild<QLineEdit*>("origin")->setText("https://example.invalid");
	auth.findChild<QLineEdit*>("password")->setText("synthetic");
	auth.findChild<QPushButton*>("submit")->click();
	if (action["op"] != "login" || action["origin"] != "https://example.invalid"
		|| action.contains("code") || action["password"] != "synthetic") {
		return 13;
	}
	auth.updateView("login", { { "screen", "totp" } });
	auth.findChild<QLineEdit*>("code")->setText("123456");
	auth.findChild<QPushButton*>("submit")->click();
	if (action["op"] != "totp" || action["code"] != "123456" || action.size() != 2) {
		return 14;
	}
	auth.hide();
	Elsewire::SignIn *form = nullptr;
	auto stage = 0;
	std::optional<Elsewire::Channel> channel;
	channel.emplace([&](QString op, QJsonObject reply) {
		form->updateView(op, reply);
		if (malformed) {
			app.exit(channel->failed() && !form->isEnabled() ? 0 : 4);
		} else if (stage == 0 && op == "unlock" && reply["screen"] == "locked"
				&& !reply["error"].toString().isEmpty()) {
			stage++;
			auto password = form->findChild<QLineEdit*>("password");
			if (!password->text().isEmpty()) {
				return app.exit(5);
			}
			password->setText("test-only local passphrase");
			form->findChild<QPushButton*>("submit")->click();
		} else if (stage == 1 && op == "unlock" && reply["screen"] == "auth"
				&& form->findChild<QLineEdit*>("origin")->isVisible()) {
			stage++;
			channel->submit({ { "op", "lock" } });
		} else {
			app.exit(stage == 2 && op == "lock" && reply["screen"] == "locked" ? 0 : 6);
		}
	});
	form = new Elsewire::SignIn(&window, [&](QJsonObject action) {
		return channel->submit(action);
	});
	if (channel->submit({ { "op", "unlock" }, { "password", QString(65536, 'a') } })) {
		return 7;
	}
	form->findChild<QLineEdit*>("password")->setText("short");
	form->findChild<QPushButton*>("submit")->click();
	if (!malformed && channel->submit({ { "op", "lock" } })) {
		return 8;
	}
	QTimer::singleShot(30000, &app, [&] { app.exit(9); });
	return app.exec();
}
