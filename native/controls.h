#pragma once

#include <QtCore/QJsonObject>
#include <QtWidgets/QDialog>
#include <functional>

class QLabel;
class QLineEdit;
class QCheckBox;
class QComboBox;
class QPushButton;

namespace Elsewire {

struct Conversation {
	qint64 peer = 0;
	bool secret = false;
	auto operator<=>(const Conversation &) const = default;
};

// Account and device operations only. The active native history determines
// the recipient. Changing conversations closes the dialog.
class Controls final : public QDialog {
public:
	Controls(QWidget *parent, Conversation current,
		std::function<void(QJsonObject)> submit);
	void refresh(const QJsonObject &view);

private:
	Conversation _current;
	std::function<void(QJsonObject)> _submit;
	QLabel *_title;
	QLabel *_state;
	QLabel *_voice;
	QLineEdit *_card;
	QCheckBox *_verified;
	QCheckBox *_preference;
	QCheckBox *_direct;
	QPushButton *_copy;
	QPushButton *_init;
	QPushButton *_pair;
	QPushButton *_switch;
	QPushButton *_listen;
	QPushButton *_dial;
	QPushButton *_answer;
	QPushButton *_mute;
	QPushButton *_end;
	QComboBox *_pending;
	QPushButton *_retry;
	bool _muted = false;
	QString _publicCard;
	QStringList _requests;
};

} // namespace Elsewire
