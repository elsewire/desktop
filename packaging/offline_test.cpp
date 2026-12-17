// SPDX-License-Identifier: GPL-3.0-or-later
#include "offline_network.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QTimer>
#include <QtNetwork/QNetworkReply>
#include <QtNetwork/QTcpServer>

int main(int argc, char **argv) {
	QCoreApplication app(argc, argv);
	QTcpServer server;
	if (!server.listen(QHostAddress::LocalHost)) {
		return 1;
	}
	QObject::connect(&server, &QTcpServer::newConnection, [&] {
		app.exit(2);
	});
	const QNetworkRequest request(QUrl(QStringLiteral("http://127.0.0.1:%1/test")
		.arg(server.serverPort())));
	ElsewireOfflineManager manager;
	auto finished = 0;
	QObject::connect(&manager, &QNetworkAccessManager::finished,
		[&](QNetworkReply *reply) {
			if (reply->error() != QNetworkReply::ProtocolUnknownError
				|| reply->url() == request.url()) {
				app.exit(3);
			} else if (++finished == 6) {
				app.exit(server.hasPendingConnections() ? 4 : 0);
			}
			reply->deleteLater();
		});
	manager.get(request);
	manager.post(request, QByteArray("test"));
	manager.put(request, QByteArray("test"));
	manager.head(request);
	manager.deleteResource(request);
	manager.sendCustomRequest(request, QByteArray("PATCH"), QByteArray("test"));
	QTimer::singleShot(5000, &app, [&] { app.exit(5); });
	return app.exec();
}
