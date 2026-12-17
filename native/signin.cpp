#include "signin.h"

#include <QtCore/QEvent>
#include <QtWidgets/QFormLayout>
#include <QtWidgets/QLabel>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QMessageBox>
#include <QtWidgets/QPushButton>
#include <QtWidgets/QVBoxLayout>

namespace Elsewire {

void confirmLogout(QWidget *parent, std::function<void()> confirmed) {
	auto box = new QMessageBox(QMessageBox::Warning, "Clear this account?",
		"Signing out removes saved conversations and unsent messages "
		"from this device. Lock instead to keep them.",
		QMessageBox::Cancel, parent);
	box->setAttribute(Qt::WA_DeleteOnClose);
	const auto remove = box->addButton("Sign out and clear", QMessageBox::DestructiveRole);
	QObject::connect(remove, &QPushButton::clicked, box, std::move(confirmed));
	box->open();
}

SignIn::SignIn(QWidget *parent, Submit submit)
: QWidget(parent)
, _submit(std::move(submit)) {
	parent->installEventFilter(this);
	setGeometry(parent->rect());
	setAutoFillBackground(true);
	auto layout = new QVBoxLayout(this);
	auto panel = new QWidget(this);
	panel->setMaximumWidth(420);
	layout->addWidget(panel, 0, Qt::AlignCenter);
	auto form = new QVBoxLayout(panel);
	auto title = new QLabel("Elsewire", panel);
	auto font = title->font();
	font.setPointSize(22);
	font.setBold(true);
	title->setFont(font);
	form->addWidget(title);
	_fields = new QFormLayout;
	form->addLayout(_fields);
	const auto add = [&](QString key, QString label, QString hint = {}) {
		auto edit = new QLineEdit(panel);
		edit->setObjectName(key);
		edit->setPlaceholderText(hint);
		edit->setMinimumWidth(210);
		if (key == "password" || key == "code") {
			edit->setEchoMode(QLineEdit::Password);
		}
		_fields->addRow(label, edit);
		_inputs.insert(key, edit);
		connect(edit, &QLineEdit::returnPressed, this, &SignIn::send);
	};
	add("origin", "Server URL", "https://example.org");
	add("instance", "Instance");
	add("email", "Email");
	add("code", "Code");
	add("username", "Username");
	add("display_name", "Display name");
	add("password", "Password");
	_status = new QLabel(panel);
	_status->setTextFormat(Qt::PlainText);
	_status->setWordWrap(true);
	form->addWidget(_status);
	_primary = new QPushButton(panel);
	_primary->setObjectName("submit");
	_other = new QPushButton(panel);
	_lock = new QPushButton("Lock", panel);
	_clear = new QPushButton("Sign out and clear…", panel);
	for (auto button : { _primary, _other, _lock, _clear }) {
		form->addWidget(button);
	}
	connect(_primary, &QPushButton::clicked, this, &SignIn::send);
	connect(_other, &QPushButton::clicked, this, [this] {
		setMode(_mode == "login" ? "code" : "login");
	});
	connect(_lock, &QPushButton::clicked, this, [this] {
		_submit({ { "op", "lock" } });
	});
	connect(_clear, &QPushButton::clicked, this, [this] {
		confirmLogout(this, [this] { _submit({ { "op", "logout" } }); });
	});
	_clear->hide();
	setMode("unlock");
	show();
}

bool SignIn::eventFilter(QObject *object, QEvent *event) {
	if (object == parentWidget() && event->type() == QEvent::Resize) {
		setGeometry(parentWidget()->rect());
	}
	return false;
}

void SignIn::setMode(const QString &mode) {
	_mode = mode;
	const auto signup = mode == "signup";
	const auto login = mode == "login";
	const auto unlock = mode == "unlock";
	const auto totp = mode == "totp";
	_inputs["password"]->clear();
	_inputs["code"]->clear();
	_inputs["origin"]->setReadOnly(signup);
	_inputs["email"]->setReadOnly(signup);
	_inputs["password"]->setPlaceholderText(unlock ? "Local passphrase (10+ characters)" : "");
	_inputs["code"]->setPlaceholderText(totp ? "Authenticator code" : "Email code");
	_fields->setRowVisible(_inputs["origin"], !unlock && !totp);
	_fields->setRowVisible(_inputs["email"], !unlock && !totp);
	_fields->setRowVisible(_inputs["instance"], login);
	_fields->setRowVisible(_inputs["username"], signup);
	_fields->setRowVisible(_inputs["display_name"], signup);
	_fields->setRowVisible(_inputs["code"], signup || totp);
	_fields->setRowVisible(_inputs["password"], login || signup || unlock);
	_primary->setText(unlock ? "Open vault" : totp ? "Verify"
		: signup ? "Create account" : login ? "Sign in" : "Send email code");
	_other->setText(login ? "Create an account" : "Back to sign in");
	_other->setVisible(!unlock && !totp);
	_lock->setVisible(!unlock);
	_inputs[unlock ? "password" : (signup || totp) ? "code" : "origin"]->setFocus();
}

void SignIn::send() {
	QJsonObject action{ { "op", _mode } };
	for (auto i = _inputs.begin(); i != _inputs.end(); ++i) {
		if (_fields->isRowVisible(i.value())) {
			action.insert(i.key(), i.value()->text());
		}
	}
	if (_submit(action)) {
		_inputs["password"]->clear();
		_inputs["code"]->clear();
		setEnabled(false);
	} else {
		_status->setText("Request too long or worker unavailable.");
	}
}

void SignIn::updateView(const QString &op, const QJsonObject &view) {
	setEnabled(!op.isEmpty());
	const auto screen = view["screen"].toString();
	const auto error = view["error"].toString();
	if (screen == "locked" || screen == "totp") {
		for (auto input : _inputs) {
			input->clear();
		}
		setMode(screen == "locked" ? "unlock" : "totp");
	} else if (op == "code" && error.isEmpty()) {
		setMode("signup");
	} else if (_mode != "signup" && _mode != "code") {
		setMode("login");
	}
	_clear->setVisible(view["can_discard"].toBool());
	_status->setText(error.isEmpty() ? view["notice"].toString() : error);
}

} // namespace Elsewire
