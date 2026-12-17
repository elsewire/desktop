#include "bridge.h"

#include "channel.h"
#include "controls.h"
#include "signin.h"

#include "ui/accessible/ui_accessible_item.h"
#include "core/shortcuts.h"
#include "main/main_session_settings.h"
#include "data/data_session.h"
#include "data/data_user.h"
#include "history/history.h"
#include "history/history_item.h"
#include "main/main_account.h"
#include "main/main_session.h"
#include "mainwindow.h"
#include "window/window_session_controller.h"

#include <QtCore/QDateTime>
#include <QtCore/QJsonArray>
#include <QtCore/QPointer>
#include <QtCore/QSet>
#include <QtWidgets/QApplication>
#include <limits>
#include <map>
#include <tuple>

namespace Elsewire {
namespace {

// Telegram reserves bits in its peer IDs. Never truncate a server ID into
// that address space or let both channels of a recipient share a draft.
constexpr quint64 kSelf = 1ULL << 40;

MTPUser localUser(quint64 id, QString name, QString username) {
	using Flag = MTPDuser::Flag;
	return MTP_user(
		MTP_flags(Flag::f_first_name | Flag::f_username | Flag::f_access_hash
			| (id == kSelf ? Flag::f_self : Flag::f_contact)),
		MTP_long(id), MTP_long(1), MTP_string(name), MTPstring(),
		MTP_string(username), MTPstring(), MTPUserProfilePhoto(),
		MTPUserStatus(), MTPint(), MTPVector<MTPRestrictionReason>(),
		MTPstring(), MTPstring(), MTPEmojiStatus(), MTPVector<MTPUsername>(),
		MTPRecentStory(), MTPPeerColor(), MTPPeerColor(), MTPint(),
		MTPlong(), MTPlong(), MTPlong());
}

using MessageKey = std::tuple<Conversation, bool, QString>;

class Bridge final : public QObject {
public:
	Bridge(MainWindow *window, QWidget *body);
	void showSignIn();
	void controls();
	void activate(quint64 id);
	bool submit(QJsonObject request, std::function<void()> queued = {});
	void send(quint64 id, QString text, std::function<void()> queued);
	QString delivery(const HistoryItem *item) const;
	bool projected(quint64 id) const;
	QString channelName(quint64 id) const;

private:
	void tick();
	void closeSession();
	void lock();
	void receive(QString op, QJsonObject view);
	void peer(Conversation chat, const QJsonObject &profile);
	void messages(bool secret, const QJsonArray &messages);
	void open(Conversation chat);
	void toast(QString text);

	MainWindow *_window;
	QWidget *_body;
	QPointer<SignIn> _login;
	QPointer<Controls> _controls;
	QTimer _clock;
	Channel _channel;
	QJsonObject _view;
	QJsonObject _next;
	std::function<void()> _queued;
	QString _pending;
	qint64 _pendingPeer = 0;
	Conversation _active;
	std::map<Conversation, quint64> _local;
	std::map<quint64, Conversation> _remote;
	std::map<MessageKey, MsgId> _messages;
	std::map<MsgId, QString> _delivery;
	bool _locking = false;
	bool _hangup = false;
	qint64 _poll = 0;
};

QPointer<Bridge> instance;

Bridge::Bridge(MainWindow *window, QWidget *body)
: QObject(window)
, _window(window)
, _body(body)
, _channel([this](QString op, QJsonObject view) {
	receive(std::move(op), std::move(view));
}) {
	// Use the existing Ctrl+L action. A second application shortcut would
	// make the key ambiguous and could leave an unlocked session visible.
	Shortcuts::Requests() | rpl::on_next([this](not_null<Shortcuts::Request*> request) {
		if (request->check(Shortcuts::Command::Lock, 1)) {
			request->handle([this] {
				lock();
				return true;
			});
		}
	}, window->lifetime());
	connect(qApp, &QGuiApplication::applicationStateChanged, this, [this](Qt::ApplicationState s) {
		if (s != Qt::ApplicationActive && _active.secret) {
			_hangup = true;
			tick();
		}
	});
	connect(&_clock, &QTimer::timeout, this, &Bridge::tick);
	_clock.start(400);
}

void Bridge::showSignIn() {
	if (!_login) {
		_login = new SignIn(_body, [this](QJsonObject action) {
			return submit(action);
		});
	}
	_login->raise();
}

void Bridge::closeSession() {
	_view = {};
	_next = {};
	_queued = {};
	_active = {};
	_hangup = false;
	if (_controls) {
		_controls->close();
		_controls = nullptr;
	}
	if (_window->account().sessionExists()) {
		_window->account().forcedLogOut();
	}
	_local.clear();
	_remote.clear();
	_messages.clear();
	_delivery.clear();
}

void Bridge::lock() {
	if (_locking || _channel.failed()) {
		return;
	}
	_locking = true;
	closeSession();
	showSignIn();
	_login->updateView({}, { { "screen", "locked" } });
	if (!_channel.busy()) {
		submit({ { "op", "lock" } });
	}
}

void Bridge::tick() {
	// Reading absent keys with mutable operator[] inserts null. A timer
	// before the first unlock must leave the previous account empty.
	if (_view.value("screen") != "chat") {
		return;
	}
	const auto now = QDateTime::currentMSecsSinceEpoch();
	if (now >= _view.value("expires_at_ms").toInteger()) {
		return lock();
	}
	const auto voice = _view.value("voice").toObject();
	if (_window->isMinimized() || !_window->isVisible()
		|| qApp->applicationState() != Qt::ApplicationActive) {
		_hangup = true;
	}
	const auto next = _next.value("op").toString();
	if (_hangup && (next == "listen" || next == "dial" || next == "answer"
		|| next == "mute" || next == "hangup")) {
		_next = {};
	}
	if (_channel.busy()) {
		return;
	}
	if (std::exchange(_hangup, false) && !voice.isEmpty()) {
		submit({ { "op", "hangup" } });
	} else if (!_next.isEmpty()) {
		if (!submit(std::exchange(_next, QJsonObject{}))) {
			_queued = {};
		}
	} else if (now >= _poll) {
		submit({ { "op", "poll" } });
	} else if (!voice.isEmpty()) {
		submit({ { "op", "voice_status" } });
	}
}

bool Bridge::submit(QJsonObject request, std::function<void()> queued) {
	if (_channel.busy()) {
		if ((_pending == "poll" || _pending == "voice_status")
			&& _next.isEmpty() && !_locking) {
			_next = request;
			_queued = std::move(queued);
			return true;
		}
		toast("Please wait for the current request.");
		return false;
	}
	if (!_channel.submit(request)) {
		toast("Request too long or worker unavailable.");
		return false;
	}
	_pending = request.value("op").toString();
	_pendingPeer = request.value("peer").toInteger();
	if (queued) {
		_queued = std::move(queued);
	}
	return true;
}

void Bridge::toast(QString text) {
	if (auto controller = _window->sessionController(); controller && !text.isEmpty()) {
		controller->showToast(text);
	}
}

void Bridge::receive(QString op, const QJsonObject view) {
	_pending.clear();
	const auto target = std::exchange(_pendingPeer, 0);
	if (_locking && op != "lock" && !_channel.failed()) {
		submit({ { "op", "lock" } });
		return;
	}
	_locking = false;
	const auto unchanged = view["unchanged"].toBool();
	const auto &current = unchanged ? std::as_const(_view) : view;
	const auto now = QDateTime::currentMSecsSinceEpoch();
	if (op == "poll") {
		_poll = now + (current["error"].toString().isEmpty() ? 2500 : 15000);
	}
	if (unchanged) {
		if (current["screen"] != "chat" || current["expires_at_ms"].toInteger() <= now) {
			return lock();
		}
		if (!_next.isEmpty() || _hangup) {
			tick();
		}
		return;
	}
	if (view["screen"] != "chat") {
		closeSession();
		showSignIn();
		_login->updateView(op, view);
		return;
	}
	if (view["expires_at_ms"].toInteger() <= now
		|| (_view.value("screen") == "chat" && view["own_id"] != _view.value("own_id"))) {
		return lock();
	}
	auto &account = _window->account();
	const auto first = !account.sessionExists();
	if (first) {
		delete _login.data();
		const auto name = view["username"].toString();
		account.createSession(localUser(kSelf, name, name));
		_poll = now + 2500;
	}
	const auto secret = view["secret"].toObject();
	const auto previousSecret = _view.value("secret").toObject();
	if (first || view["peers"] != _view.value("peers")
		|| secret["peers"] != previousSecret["peers"]) {
		auto paired = QSet<qint64>();
		for (const auto id : secret["peers"].toArray()) {
			paired.insert(id.toInteger());
		}
		for (const auto value : view["peers"].toArray()) {
			const auto profile = value.toObject();
			const auto id = profile["id"].toInteger();
			peer({ id, false }, profile);
			if (paired.contains(id)) {
				peer({ id, true }, profile);
			}
		}
	}
	auto &data = account.session().data();
	if (first || view["messages"] != _view.value("messages")) {
		messages(false, view["messages"].toArray());
	}
	if (first || secret["messages"] != previousSecret["messages"]) {
		messages(true, secret["messages"].toArray());
	}
	if (first) {
		data.contactsLoaded() = true;
		data.chatsListDone(nullptr);
		data.chatsListChanged(nullptr);
	}
	data.sendHistoryChangeNotifications();
	const auto changed = view["notice"] != _view.value("notice")
		|| view["error"] != _view.value("error");
	_view = view;
	if (_controls) {
		_controls->refresh(view);
	}
	if (op == "send" || op == "secret_send") {
		auto done = std::exchange(_queued, {});
		if (view["queued"].toBool() && done) {
			done();
		}
	}
	if (changed || (op != "poll" && op != "voice_status")) {
		toast(view["error"].toString().isEmpty() ? view["notice"].toString() : view["error"].toString());
	}
	const auto selected = view["selected"].toInteger();
	if (selected) {
		const auto paired = secret["peers"].toArray().contains(selected);
		auto prefer = secret["enabled"].toBool() || paired;
		for (const auto value : view["messages"].toArray()) {
			if (value.toObject()["peer"].toInteger() == selected) {
				prefer = false;
				break;
			}
		}
		open({ selected, prefer && paired });
		if (prefer && !paired) {
			controls();
		}
	} else if (op == "pair" && view["error"].toString().isEmpty() && _active.peer == target) {
		open({ target, true });
	} else if (first && _local.empty()) {
		toast("Type @username in Search and press Enter to start a conversation.");
	}
	if (!_next.isEmpty() || _hangup) {
		tick();
	}
}

void Bridge::peer(Conversation chat, const QJsonObject &profile) {
	auto &data = _window->account().session().data();
	const auto [it, added] = _local.emplace(chat, kSelf + 1 + _local.size());
	const auto id = it->second;
	_remote[id] = chat;
	const auto username = profile["username"].toString();
	auto name = profile["display_name"].toString();
	if (name.isEmpty()) {
		name = username;
	}
	if (chat.secret) {
		name = "Secret Chat · " + name;
	}
	const auto user = data.processUser(localUser(id, name, chat.secret ? QString() : username));
	if (added) {
		const auto history = data.history(user);
		history->clearFolder();
		history->setUnreadCount(0);
		history->addOlderSlice({});
		history->addNewerSlice({});
		history->setChatListTimeId(TimeId(QDateTime::currentSecsSinceEpoch()));
		history->updateChatListExistence();
	}
}

void Bridge::messages(bool secret, const QJsonArray &messages) {
	auto &session = _window->account().session();
	auto &data = session.data();
	for (const auto value : messages) {
		const auto message = value.toObject();
		const auto chat = Conversation{ message["peer"].toInteger(), secret };
		const auto local = _local.find(chat);
		if (local == _local.end()) {
			continue;
		}
		const auto peerId = peerFromUser(UserId(local->second));
		const auto out = message["outgoing"].toBool();
		const auto key = MessageKey{ chat, out, message["request_id"].toString() };
		// Secret envelopes contain no timestamp. Use observation time to
		// position them locally and label it separately from server time.
		const auto epoch = message["accepted_at_ms"].toInteger() / 1000;
		const auto dated = !secret && epoch > 0 && epoch <= std::numeric_limits<TimeId>::max();
		auto status = out ? message["status"].toString() : QString();
		if (!dated) {
			status = out ? status + " · local" : "local";
		}
		if (const auto found = _messages.find(key); found != _messages.end()) {
			const auto id = found->second;
			if (auto item = data.message(peerId, id)) {
				if (out && _delivery[id] != status) {
					_delivery[id] = status;
					if (dated && item->date() != TimeId(epoch)) {
						item->updateDate(TimeId(epoch));
						if (item->history()->lastMessage() == item) {
							item->history()->setChatListTimeId(TimeId(epoch));
						}
					} else {
						data.requestItemViewRefresh(item);
					}
				}
				continue;
			}
		}
		const auto id = data.nextLocalMessageId();
		_messages[key] = id;
		if (!status.isEmpty()) {
			_delivery[id] = status;
		}
		const auto history = data.history(peerId);
		auto flags = MessageFlag::HasFromId | MessageFlag::Silent;
		if (out) {
			flags |= MessageFlag::Outgoing;
		}
		if (secret) {
			flags |= MessageFlag::NoForwards;
		}
		history->addNewLocalMessage({
			.id = id,
			.flags = flags,
			.from = out ? session.userPeerId() : peerId,
			.date = TimeId(dated ? epoch : QDateTime::currentSecsSinceEpoch()),
		}, TextWithEntities{ message["text"].toString() }, MTP_messageMediaEmpty());
	}
}

QString Bridge::delivery(const HistoryItem *item) const {
	const auto i = _delivery.find(item->id);
	return i == _delivery.end() ? QString() : i->second;
}

void Bridge::open(Conversation chat) {
	if (const auto i = _local.find(chat); i != _local.end()) {
		_window->sessionController()->showPeerHistory(peerFromUser(UserId(i->second)));
	}
}

void Bridge::activate(quint64 id) {
	const auto next = projected(id) ? _remote.at(id) : Conversation{};
	if (_active != next) {
		if (_controls) {
			_controls->close();
			_controls = nullptr;
		}
		if (_active.secret) {
			_hangup = true;
			tick();
		}
		_active = next;
	}
}

bool Bridge::projected(quint64 id) const {
	return _remote.contains(id);
}

QString Bridge::channelName(quint64 id) const {
	if (!projected(id)) {
		return {};
	}
	return _remote.at(id).secret
		? "End-to-end encrypted · Verified device"
		: "Cloud chat";
}

void Bridge::controls() {
	if (!_window->account().sessionExists()) {
		return;
	}
	if (!_controls) {
		_controls = new Controls(_window, _active, [this](QJsonObject action) {
			if (action["op"] == "switch") {
				open({ _active.peer, !_active.secret });
			} else if (action["op"] == "lock") {
				lock();
			} else {
				submit(action);
			}
		});
	}
	_controls->refresh(_view);
	_controls->open();
}

void Bridge::send(quint64 id, QString text, std::function<void()> queued) {
	if (!projected(id) || text.trimmed().isEmpty()) {
		return;
	}
	const auto chat = _remote.at(id);
	submit({ { "op", chat.secret ? "secret_send" : "send" },
		{ "peer", chat.peer }, { "text", text } }, std::move(queued));
}

} // namespace

void signIn(MainWindow *window, QWidget *body) {
	if (!instance) {
		instance = new Bridge(window, body);
	}
	instance->showSignIn();
}

void showControls() {
	if (instance) {
		instance->controls();
	}
}

void lookup(QString username) {
	if (instance) {
		instance->submit({ { "op", "lookup" }, { "username", username } });
	}
}

void activate(quint64 id) {
	if (instance) {
		instance->activate(id);
	}
}

bool projected(quint64 id) {
	return instance && instance->projected(id);
}

QString channelName(quint64 id) {
	return instance ? instance->channelName(id) : QString();
}

QString delivery(const HistoryItem *item) {
	return instance ? instance->delivery(item) : QString();
}

void send(quint64 id, QString text, std::function<void()> queued) {
	if (instance) {
		instance->send(id, std::move(text), std::move(queued));
	}
}

} // namespace Elsewire
