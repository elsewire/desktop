// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once

#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkRequest>

// Preserve Qt's asynchronous error and finished signals without handing any
// destination, header or payload to a network backend, including on redirects.
class ElsewireOfflineManager final : public QNetworkAccessManager {
public:
	using QNetworkAccessManager::QNetworkAccessManager;

protected:
	QNetworkReply *createRequest(
			Operation,
			const QNetworkRequest &,
			QIODevice *) override {
		return QNetworkAccessManager::createRequest(
			GetOperation,
			QNetworkRequest(QUrl(QStringLiteral("elsewire-disabled:/"))),
			nullptr);
	}
};
