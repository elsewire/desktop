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
	auth.updateView("totp", { { "screen", "auth" }, { "error", "Expired code" } });
	auto origin = auth.findChild<QLineEdit*>("origin");
	auto email = auth.findChild<QLineEdit*>("email");
	auto password = auth.findChild<QLineEdit*>("password");
	auto code = auth.findChild<QLineEdit*>("code");
	auto submit = auth.findChild<QPushButton*>("submit");
	origin->setText("https://example.invalid");
	email->setText("fern@example.invalid");
	password->setText("previous sign-in");
	auth.findChild<QLineEdit*>("instance")->setText("test");
	for (const auto button : auth.findChildren<QPushButton*>()) {
		if (button->text() == "Create an account") {
			button->click();
		}
	}
	submit->click();
	if (action["op"] != "code" || action.size() != 3 || !password->text().isEmpty()
		|| action["origin"] != origin->text() || action["email"] != email->text()) {
		return 21;
	}
	auth.updateView("code", { { "screen", "auth" } });
	if (!origin->isReadOnly() || !email->isReadOnly() || !code->isVisible()) {
		return 22;
	}
	auto name = auth.findChild<QLineEdit*>("display_name");
	name->setText(QStringLiteral("Fern 猫"));
	auth.findChild<QLineEdit*>("username")->setText("fern");
	code->setText("654321");
	password->setText("signup fixture");
	submit->click();
	if (action["op"] != "signup" || action["display_name"] != name->text()
		|| action["code"] != "654321" || action["password"] != "signup fixture"
		|| action.contains("instance") || !password->text().isEmpty() || !code->text().isEmpty()) {
		return 23;
	}
	auth.updateView("signup", { { "screen", "auth" }, { "error", "Invalid code" } });
	if (!code->isVisible() || !origin->isReadOnly() || name->text().isEmpty()) {
		return 24;
	}
	auth.updateView("lock", { { "screen", "locked" } });
	for (const auto input : auth.findChildren<QLineEdit*>()) {
		if (!input->text().isEmpty()) {
			return 25;
		}
	}
	auth.hide();
	Elsewire::SignIn *form = nullptr;
	const auto port = qEnvironmentVariableIntValue("ELSEWIRE_TEST_PORT");
	enum class Stage { ShortPassphrase, Unlock, Code, Rejected, Signup, Logout, Lock };
	auto stage = Stage::ShortPassphrase;
	std::optional<Elsewire::Channel> channel;
	channel.emplace([&](QString op, QJsonObject reply) {
		form->updateView(op, reply);
		const auto input = [&](const char *name) { return form->findChild<QLineEdit*>(name); };
		const auto submitForm = form->findChild<QPushButton*>("submit");
		const auto signup = [&](const QString &emailCode) {
			input("code")->setText(emailCode);
			input("password")->setText("signup fixture");
			submitForm->click();
		};
		const auto ok = reply["error"].toString().isEmpty();
		const auto screen = reply["screen"].toString();
		if (malformed) {
			app.exit(channel->failed() && !form->isEnabled() ? 0 : 4);
		} else if (stage == Stage::ShortPassphrase && op == "unlock" && screen == "locked" && !ok) {
			stage = Stage::Unlock;
			if (!input("password")->text().isEmpty()) {
				return app.exit(5);
			}
			input("password")->setText("test-only local passphrase");
			submitForm->click();
		} else if (stage == Stage::Unlock && op == "unlock" && screen == "auth" && ok
				&& input("origin")->isVisible()) {
			if (port > 0 && port <= 65535) {
				stage = Stage::Code;
				for (const auto button : form->findChildren<QPushButton*>()) {
					if (button->text() == "Create an account") {
						button->click();
					}
				}
				input("origin")->setText(QString("http://127.0.0.1:%1").arg(port));
				input("email")->setText("fern@example.invalid");
				submitForm->click();
			} else {
				stage = Stage::Lock;
				channel->submit({ { "op", "lock" } });
			}
		} else if (stage == Stage::Code && op == "code" && screen == "auth" && ok
				&& input("code")->isVisible() && input("email")->isReadOnly()) {
			stage = Stage::Rejected;
			input("display_name")->setText(QStringLiteral("Fern 猫"));
			input("username")->setText("fern");
			signup("000999");
		} else if (stage == Stage::Rejected && op == "signup" && screen == "auth" && !ok
				&& input("code")->text().isEmpty() && input("password")->text().isEmpty()
				&& input("code")->isVisible() && input("origin")->isReadOnly()) {
			stage = Stage::Signup;
			signup("654321");
		} else if (stage == Stage::Signup && op == "signup" && screen == "chat" && ok
				&& reply["own_id"].toInteger() == peer && reply["username"] == "fern") {
			stage = Stage::Logout;
			channel->submit({ { "op", "logout" } });
		} else if (stage == Stage::Logout && op == "logout" && screen == "auth" && ok) {
			stage = Stage::Lock;
			channel->submit({ { "op", "lock" } });
		} else if (stage == Stage::Lock && op == "lock" && screen == "locked" && ok) {
			app.exit(0);
		} else {
			qWarning("Unexpected worker reply at stage %d", int(stage));
			app.exit(6);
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
