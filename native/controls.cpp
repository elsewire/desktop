#include "controls.h"
#include "signin.h"

#include <QtCore/QJsonArray>
#include <QtGui/QClipboard>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QLabel>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QPushButton>
#include <QtWidgets/QVBoxLayout>

namespace Elsewire {

Controls::Controls(QWidget *parent, Conversation current,
		std::function<void(QJsonObject)> submit)
: QDialog(parent)
, _current(current)
, _submit(std::move(submit)) {
	setWindowTitle("Elsewire");
	setAttribute(Qt::WA_DeleteOnClose);
	auto layout = new QVBoxLayout(this);
	const auto label = [&] {
		auto text = new QLabel(this);
		text->setTextFormat(Qt::PlainText);
		text->setWordWrap(true);
		layout->addWidget(text);
		return text;
	};
	const auto button = [&](QString title, auto callback) {
		auto item = new QPushButton(title, this);
		item->setAutoDefault(false);
		connect(item, &QPushButton::clicked, this, callback);
		layout->addWidget(item);
		return item;
	};
	const auto check = [&](QString title) {
		auto item = new QCheckBox(title, this);
		layout->addWidget(item);
		return item;
	};
	_title = label();
	_state = label();
	_preference = check("Prefer Secret Chats for new contacts");
	connect(_preference, &QCheckBox::clicked, this, [this](bool on) {
		_submit({ { "op", "prefer_secret" }, { "enabled", on } });
	});
	_init = button("Create my device card", [this] {
		_submit({ { "op", "init_card" } });
	});
	_copy = button("Copy my public card", [this] {
		QApplication::clipboard()->setText(_publicCard);
	});
	_card = new QLineEdit(this);
	_card->setPlaceholderText("Paste their public device card");
	layout->addWidget(_card);
	_verified = check("I verified this card with the recipient out of band");
	_pair = button("Pair verified device", [this] {
		if (_verified->isChecked() && !_card->text().trimmed().isEmpty()) {
			_submit({ { "op", "pair" }, { "peer", _current.peer }, { "card", _card->text() } });
		} else {
			_state->setText("Verify the device card before pairing.");
		}
	});
	connect(_card, &QLineEdit::textChanged, this, [this] { _verified->setChecked(false); });
	_switch = button(current.secret ? "Open cloud chat" : "Open Secret Chat", [this] {
		_submit({ { "op", "switch" } });
	});
	_voice = label();
	_direct = check("Allow direct calls (mutual opt-in shares your local IP)");
	_listen = button("Listen for calls", [this] {
		_submit({ { "op", "listen" }, { "peer", _current.peer },
			{ "contact", _direct->isChecked() } });
	});
	_dial = button("Call", [this] {
		_submit({ { "op", "dial" }, { "peer", _current.peer } });
	});
	_answer = button("Answer", [this] {
		_submit({ { "op", "answer" }, { "peer", _current.peer } });
	});
	_mute = button("Mute", [this] {
		_submit({ { "op", "mute" }, { "peer", _current.peer }, { "enabled", !_muted } });
	});
	_end = button("End call and stop listening", [this] {
		_submit({ { "op", "hangup" } });
	});
	_pending = new QComboBox(this);
	layout->addWidget(_pending);
	_retry = button("Retry pending message", [this] {
		if (_pending->currentIndex() >= 0) {
			_submit({ { "op", _current.secret ? "secret_retry" : "retry" },
				{ "request_id", _pending->currentText() } });
		}
	});
	button("Lock", [this] { _submit({ { "op", "lock" } }); });
	button("Sign out and clear…", [this] {
		confirmLogout(this, [this] { _submit({ { "op", "logout" } }); });
	});
}

void Controls::refresh(const QJsonObject &view) {
	const auto secret = view["secret"].toObject();
	const auto paired = secret["peers"].toArray().contains(_current.peer);
	auto title = view["me"].toString();
	for (const auto value : view["peers"].toArray()) {
		const auto peer = value.toObject();
		if (peer["id"].toInteger() == _current.peer) {
			title += "\n@" + peer["username"].toString()
				+ " · ID " + QString::number(_current.peer)
				+ (_current.secret ? " · Secret Chat" : " · Cloud chat");
		}
	}
	_title->setText(title);
	auto state = view["error"].toString();
	if (state.isEmpty()) {
		state = view["notice"].toString();
	}
	if (state.isEmpty() && !_current.peer) {
		state = "Enter @username in Search and press Enter to start a conversation.";
	}
	_state->setText(state);
	_preference->setChecked(secret["enabled"].toBool());
	_publicCard = secret["card"].toString();
	_init->setVisible(_publicCard.isEmpty());
	_copy->setVisible(!_publicCard.isEmpty());
	const auto pairing = _current.peer && !paired && !_publicCard.isEmpty();
	_card->setVisible(pairing);
	_verified->setVisible(pairing);
	_pair->setVisible(pairing);
	_switch->setVisible(paired);
	const auto listener = view["voice"].toObject();
	const auto voice = (_current.secret && listener["peer"].toInteger() == _current.peer)
		? listener : QJsonObject{};
	const auto phase = voice["phase"].toString();
	_muted = voice["muted"].toBool();
	_voice->setVisible(_current.secret);
	_voice->setText(phase.isEmpty() ? "Voice is off" : "Voice · " + phase
		+ (phase == "connected" ? (voice["direct"].toBool() ? " · direct" : " · relay") : ""));
	const auto canListen = _current.secret && paired && listener.isEmpty();
	_direct->setVisible(canListen);
	_listen->setVisible(canListen);
	_dial->setVisible(phase == "idle");
	_answer->setVisible(phase == "ringing");
	_mute->setVisible(phase == "connected");
	_mute->setText(_muted ? "Unmute" : "Mute");
	_end->setVisible(!phase.isEmpty());
	auto pending = QStringList();
	for (const auto value : (_current.secret ? secret : view)["messages"].toArray()) {
		const auto item = value.toObject();
		if (item["peer"].toInteger() == _current.peer
			&& item["outgoing"].toBool() && item["status"] == "pending") {
			pending.push_back(item["request_id"].toString());
		}
	}
	if (_requests != pending) {
		const auto selected = _pending->currentText();
		_requests = std::move(pending);
		_pending->clear();
		_pending->addItems(_requests);
		_pending->setCurrentText(selected);
	}
	_pending->setVisible(_pending->count() > 0);
	_retry->setVisible(_pending->count() > 0);
	adjustSize();
}

} // namespace Elsewire
