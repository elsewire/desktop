#pragma once

#include <QtCore/QJsonObject>
#include <QtCore/QProcess>
#include <QtCore/QTimer>
#include <functional>

namespace Elsewire {

// Exactly one reply belongs to each write. No sequence number is needed
// because a failed channel is terminal, including timeouts and partial frames.
class Channel final : public QObject {
public:
	using Receive = std::function<void(QString, QJsonObject)>;
	explicit Channel(Receive receive);
	~Channel() override;
	bool submit(QJsonObject request);
	bool busy() const;
	bool failed() const;

private:
	void read();
	void fail();
	Receive _receive;
	QProcess _process;
	QTimer _timeout;
	QByteArray _buffer;
	QString _op;
	bool _chat = false;
	bool _compact = false;
	bool _failed = false;
};

bool validView(const QJsonObject &view);

} // namespace Elsewire
