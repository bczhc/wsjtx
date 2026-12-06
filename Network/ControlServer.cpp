#include "ControlServer.hpp"

#include <QDebug>
#include <QDir>
#include <QFile>
#include <QJsonDocument>
#include <QJsonParseError>
#include <QRegularExpression>

ControlServer::ControlServer (QString const& rig_name, QObject * parent)
  : QObject {parent}
  , m_socketPath {resolveSocketPath (rig_name)}
  , m_server {new QLocalServer {this}}
{
  connect (m_server, &QLocalServer::newConnection, this, &ControlServer::onNewConnection);
}

ControlServer::~ControlServer ()
{
  for (auto * client : m_clients)
    {
      client->disconnect (this);
      client->close ();
      client->deleteLater ();
    }
  m_clients.clear ();
  m_buffers.clear ();
  if (m_server)
    {
      m_server->close ();
    }
  QLocalServer::removeServer (m_socketPath);
}

QString ControlServer::resolveSocketPath (QString const& rig_name)
{
  auto env_path = qEnvironmentVariable ("WSJTX_CTL_SOCKET").trimmed ();
  if (!env_path.isEmpty ())
    {
      return env_path;
    }

  auto trimmed = rig_name.trimmed ();
  if (trimmed.isEmpty () || trimmed == QStringLiteral ("WSJT-X"))
    {
      return QStringLiteral ("/tmp/wsjtx-ctl.sock");
    }

  auto sanitized = trimmed;
  sanitized.replace (QRegularExpression {QStringLiteral ("[^A-Za-z0-9._-]")}, QStringLiteral ("_"));
  return QStringLiteral ("/tmp/wsjtx-ctl-%1.sock").arg (sanitized);
}

bool ControlServer::start ()
{
  QLocalServer::removeServer (m_socketPath);
  if (QFile::exists (m_socketPath))
    {
      QFile::remove (m_socketPath);
    }
  m_server->setSocketOptions (QLocalServer::UserAccessOption);
  if (!m_server->listen (m_socketPath))
    {
      qWarning () << "ControlServer: failed to listen on" << m_socketPath
                  << ":" << m_server->errorString ();
      return false;
    }
  qInfo () << "ControlServer: listening on" << m_socketPath;
  return true;
}

QByteArray ControlServer::serializeLine (QJsonObject const& msg)
{
  auto bytes = QJsonDocument {msg}.toJson (QJsonDocument::Compact);
  bytes.append ('\n');
  return bytes;
}

void ControlServer::sendToClient (QLocalSocket * client, QJsonObject const& msg)
{
  if (!client || client->state () != QLocalSocket::ConnectedState)
    {
      return;
    }
  client->write (serializeLine (msg));
  client->flush ();
}

void ControlServer::broadcast (QJsonObject const& msg)
{
  if (m_clients.isEmpty ())
    {
      return;
    }
  auto const bytes = serializeLine (msg);
  for (auto * client : m_clients)
    {
      if (client && client->state () == QLocalSocket::ConnectedState)
        {
          client->write (bytes);
        }
    }
}

void ControlServer::recordAndBroadcast (QJsonObject const& msg)
{
  auto stored = msg;
  stored.insert (QStringLiteral ("is_new"), false);
  m_history.push_back (stored);
  while (m_history.size () > MAX_HISTORY)
    {
      m_history.pop_front ();
    }
  broadcast (msg);
}

void ControlServer::clearHistory (int window)
{
  if (window == 2)
    {
      m_history.clear ();
      return;
    }
  auto const drop_type = (window == 0) ? QStringLiteral ("decode") : QStringLiteral ("tx");
  std::deque<QJsonObject> kept;
  for (auto const& item : m_history)
    {
      if (item.value (QStringLiteral ("type")).toString () != drop_type)
        {
          kept.push_back (item);
        }
    }
  m_history = std::move (kept);
}

void ControlServer::replayHistory (QLocalSocket * client)
{
  if (!client || client->state () != QLocalSocket::ConnectedState)
    {
      return;
    }
  for (auto const& item : m_history)
    {
      client->write (serializeLine (item));
    }
  client->flush ();
}

void ControlServer::onNewConnection ()
{
  while (m_server->hasPendingConnections ())
    {
      auto * client = m_server->nextPendingConnection ();
      if (!client) continue;
      m_clients.append (client);
      m_buffers.insert (client, QByteArray {});
      connect (client, &QLocalSocket::readyRead, this, &ControlServer::onClientReadyRead);
      connect (client, &QLocalSocket::disconnected, this, &ControlServer::onClientDisconnected);
      emit clientConnected (client);
    }
}

void ControlServer::onClientReadyRead ()
{
  auto * client = qobject_cast<QLocalSocket *> (sender ());
  if (!client) return;

  auto & buf = m_buffers[client];
  buf.append (client->readAll ());

  // Cap buffer to avoid runaway memory from malformed clients
  if (buf.size () > 1024 * 1024)
    {
      buf.clear ();
      return;
    }

  while (true)
    {
      auto const nl = buf.indexOf ('\n');
      if (nl < 0) break;

      auto const line = buf.left (nl).trimmed ();
      buf.remove (0, nl + 1);

      if (line.isEmpty ()) continue;

      QJsonParseError err {};
      auto const doc = QJsonDocument::fromJson (line, &err);
      if (err.error != QJsonParseError::NoError || !doc.isObject ())
        {
          QJsonObject errObj;
          errObj.insert (QStringLiteral ("type"), QStringLiteral ("error"));
          errObj.insert (QStringLiteral ("message"),
                         QStringLiteral ("Invalid JSON: %1").arg (err.errorString ()));
          sendToClient (client, errObj);
          continue;
        }
      emit commandReceived (doc.object (), client);
    }
}

void ControlServer::onClientDisconnected ()
{
  auto * client = qobject_cast<QLocalSocket *> (sender ());
  if (!client) return;
  m_clients.removeAll (client);
  m_buffers.remove (client);
  client->deleteLater ();
}
