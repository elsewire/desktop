#pragma once

#include <QtCore/QString>
#include <functional>

class MainWindow;
class QWidget;
class HistoryItem;

namespace Elsewire {

void signIn(MainWindow *window, QWidget *body);
void showControls();
void lookup(QString username);
void activate(quint64 nativePeer);
bool projected(quint64 nativePeer);
QString channelName(quint64 nativePeer);
QString delivery(const HistoryItem *item);
void send(quint64 nativePeer, QString text, std::function<void()> queued);

} // namespace Elsewire
