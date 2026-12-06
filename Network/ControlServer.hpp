#ifndef CONTROL_SERVER_HPP__
#define CONTROL_SERVER_HPP__

#include <QByteArray>
#include <QHash>
#include <QJsonObject>
#include <QList>
#include <QLocalServer>
#include <QLocalSocket>
#include <QObject>
#include <QString>
#include <deque>

class ControlServer : public QObject
{
  Q_OBJECT

public:
  explicit ControlServer (QString const& rig_name, QObject * parent = nullptr);
  ~ControlServer () override;

  bool start ();
  QString socketPath () const { return m_socketPath; }
  bool hasClients () const { return !m_clients.isEmpty (); }

  void broadcast (QJsonObject const& msg);
  void recordAndBroadcast (QJsonObject const& msg);
  void clearHistory (int window = 2);
  void sendToClient (QLocalSocket * client, QJsonObject const& msg);
  void replayHistory (QLocalSocket * client);

signals:
  void clientConnected (QLocalSocket * client);
  void commandReceived (QJsonObject const& cmd, QLocalSocket * client);

private slots:
  void onNewConnection ();
  void onClientReadyRead ();
  void onClientDisconnected ();

private:
  static QString resolveSocketPath (QString const& rig_name);
  static QByteArray serializeLine (QJsonObject const& msg);

  QString m_socketPath;
  QLocalServer * m_server;
  QList<QLocalSocket *> m_clients;
  QHash<QLocalSocket *, QByteArray> m_buffers;
  std::deque<QJsonObject> m_history;
  static constexpr std::size_t MAX_HISTORY = 500;
};

#endif // CONTROL_SERVER_HPP__
