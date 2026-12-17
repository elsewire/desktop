#include "channel.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QJsonArray>
#include <QtCore/QJsonDocument>
#include <QtCore/QSet>

namespace Elsewire {
namespace {

constexpr auto kRequestLimit = 65536;
constexpr auto kReplyLimit = 32 * 1024 * 1024;

bool validMessages(const QJsonValue &messages, const QSet<qint64> &peers) {
	if (!messages.isArray()) {
		return false;
	}
	QSet<std::pair<qint64, QString>> identities;
	for (const auto value : messages.toArray()) {
		const auto m = value.toObject();
		const auto peer = m["peer"].toInteger();
		if (!peers.contains(peer)) {
			return false;
		}
		const auto key = std::pair(m["outgoing"].toBool() ? -peer : peer,
			m["request_id"].toString());
		if (!m["text"].isString()
			|| !m["outgoing"].isBool()
			|| key.second.isEmpty() || identities.contains(key)
			|| m["status"].toString().isEmpty()) {
			return false;
		}
		identities.insert(key);
	}
	return true;
}

} // namespace

bool validView(const QJsonObject &view) {
	const auto screen = view["screen"].toString();
	if (!view["notice"].isString() || !view["error"].isString()
		|| view.contains("unchanged")) {
		return false;
	}
	if (screen != "chat") {
		return screen == "auth" || screen == "totp" || screen == "locked";
	}
	const auto secret = view["secret"].toObject();
	if (view["own_id"].toInteger() <= 0
		|| view["expires_at_ms"].toInteger() <= 0
		|| !view["username"].isString() || !view["me"].isString()
		|| !view["queued"].isBool() || !view["peers"].isArray()
		|| !secret["peers"].isArray() || !secret["card"].isString()
		|| !secret["enabled"].isBool()) {
		return false;
	}
	QSet<qint64> peers, paired;
	for (const auto value : view["peers"].toArray()) {
		const auto peer = value.toObject();
		const auto id = peer["id"].toInteger();
		if (id <= 0 || id == view["own_id"].toInteger()
			|| peers.contains(id) || !peer["username"].isString()
			|| !peer["display_name"].isString()) {
			return false;
		}
		peers.insert(id);
	}
	for (const auto id : secret["peers"].toArray()) {
		if (!peers.contains(id.toInteger()) || paired.contains(id.toInteger())) {
			return false;
		}
		paired.insert(id.toInteger());
	}
	const auto voice = view["voice"].toObject();
	return (view["voice"].isNull()
			|| (paired.contains(voice["peer"].toInteger())
				&& voice["phase"].isString() && voice["muted"].isBool()
				&& voice["direct"].isBool()))
		&& (view["selected"].isNull() || peers.contains(view["selected"].toInteger()))
		&& validMessages(view["messages"], peers)
		&& validMessages(secret["messages"], paired);
}

Channel::Channel(Receive receive) : _receive(std::move(receive)) {
	_timeout.setSingleShot(true);
	connect(&_timeout, &QTimer::timeout, this, &Channel::fail);
	connect(&_process, &QProcess::errorOccurred, this, &Channel::fail);
	connect(&_process, &QProcess::finished, this, &Channel::fail);
	connect(&_process, &QProcess::readyReadStandardOutput, this, &Channel::read);
	_process.setStandardErrorFile(QProcess::nullDevice());
	auto worker = QCoreApplication::applicationDirPath() + "/elsewire-worker";
#ifdef Q_OS_WIN
	worker += ".exe";
#endif
	_process.start(worker, {});
}

Channel::~Channel() {
	_process.disconnect(this);
	_process.closeWriteChannel();
	if (!_process.waitForFinished(1500)) {
		_process.kill();
		_process.waitForFinished(1000);
	}
}

bool Channel::failed() const {
	return _failed;
}

bool Channel::busy() const {
	return !_op.isEmpty();
}

bool Channel::submit(QJsonObject request) {
	const auto op = request.value("op").toString();
	if (_failed || busy() || op.isEmpty() || request.contains("compact")) {
		return false;
	}
	_compact = _chat && (op == "poll" || op == "voice_status");
	if (_compact) {
		request.insert("compact", true);
	}
	const auto bytes = QJsonDocument(request).toJson(QJsonDocument::Compact) + '\n';
	if (bytes.size() > kRequestLimit) {
		return false;
	}
	_op = op;
	_timeout.start(60000);
	if (_process.write(bytes) != bytes.size()) {
		fail();
		return false;
	}
	return true;
}

void Channel::read() {
	if (_failed) {
		return;
	}
	const auto previous = _buffer.size();
	_buffer += _process.read(kReplyLimit + 1 - previous);
	const auto end = _buffer.indexOf('\n', previous);
	if (!busy() || _buffer.size() > kReplyLimit
		|| (_buffer.size() == kReplyLimit && end < 0)
		|| (end >= 0 && end + 1 != _buffer.size())) {
		return fail();
	}
	if (end < 0) {
		return;
	}
	auto view = QJsonDocument::fromJson(_buffer).object();
	_buffer.clear();
	if (!_compact || view.size() != 1 || view.value("unchanged") != true) {
		if (!validView(view)) {
			return fail();
		}
		_chat = view.value("screen") == "chat";
	}
	_timeout.stop();
	_receive(std::exchange(_op, QString()), std::move(view));
}

void Channel::fail() {
	if (_failed) {
		return;
	}
	_failed = true;
	_op.clear();
	_timeout.stop();
	_buffer.clear();
	_process.kill();
	QTimer::singleShot(0, this, [this] {
		_receive({}, { { "screen", "locked" }, { "notice", "" },
			{ "error", "The Elsewire worker stopped. Close and reopen the app." } });
	});
}

} // namespace Elsewire
