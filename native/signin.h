#pragma once

#include <QtCore/QJsonObject>
#include <QtWidgets/QWidget>
#include <functional>

class QLabel;
class QLineEdit;
class QPushButton;
class QFormLayout;

namespace Elsewire {

void confirmLogout(QWidget *parent, std::function<void()> confirmed);

// Replaces phone-number enrollment only. Conversations use the stock client.
class SignIn final : public QWidget {
public:
	using Submit = std::function<bool(QJsonObject)>;
	SignIn(QWidget *parent, Submit submit);
	void updateView(const QString &op, const QJsonObject &view);

private:
	bool eventFilter(QObject *object, QEvent *event) override;
	void setMode(const QString &mode);
	void send();
	Submit _submit;
	QString _mode;
	QFormLayout *_fields;
	QMap<QString, QLineEdit*> _inputs;
	QLabel *_status;
	QPushButton *_primary;
	QPushButton *_other;
	QPushButton *_lock;
	QPushButton *_clear;
};

} // namespace Elsewire
