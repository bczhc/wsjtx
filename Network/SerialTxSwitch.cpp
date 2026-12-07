#include "SerialTxSwitch.hpp"

#include <QDebug>
#include <QElapsedTimer>

#ifdef Q_OS_UNIX
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <poll.h>
#include <termios.h>
#include <unistd.h>
#endif

namespace
{
#ifdef Q_OS_UNIX
  speed_t baudToSpeed (int baud)
  {
    switch (baud)
      {
      case 9600: return B9600;
      case 19200: return B19200;
      case 38400: return B38400;
      case 57600: return B57600;
      case 115200: return B115200;
#ifdef B230400
      case 230400: return B230400;
#endif
#ifdef B460800
      case 460800: return B460800;
#endif
#ifdef B921600
      case 921600: return B921600;
#endif
      default: return B115200;
      }
  }
#endif
}

SerialTxSwitch::~SerialTxSwitch ()
{
  if (isEnabled () && m_txActive)
    {
      QString ignored;
      setTx (false, &ignored);
    }
  closePort ();
}

void SerialTxSwitch::disable ()
{
  if (isEnabled () && m_txActive)
    {
      QString ignored;
      setTx (false, &ignored);
    }
  closePort ();
  m_device.clear ();
  m_txActive = false;
}

bool SerialTxSwitch::configure (QString const& device, int baud, QString * error)
{
  auto const trimmed = device.trimmed ();
  if (trimmed.isEmpty ())
    {
      disable ();
      return true;
    }

  if (m_device == trimmed && m_baud == baud && m_fd >= 0)
    {
      return true;
    }

  closePort ();
  m_device = trimmed;
  m_baud = baud > 0 ? baud : 115200;
  m_txActive = false;
  return openPort (error);
}

void SerialTxSwitch::closePort ()
{
#ifdef Q_OS_UNIX
  if (m_fd >= 0)
    {
      ::close (m_fd);
      m_fd = -1;
    }
#endif
}

bool SerialTxSwitch::openPort (QString * error)
{
#ifdef Q_OS_UNIX
  closePort ();
  auto const pathBytes = m_device.toLocal8Bit ();
  int fd = ::open (pathBytes.constData (), O_RDWR | O_NOCTTY | O_NONBLOCK);
  if (fd < 0)
    {
      if (error)
        {
          *error = QStringLiteral ("Serial TX open %1 failed: %2")
                     .arg (m_device, QString::fromLocal8Bit (std::strerror (errno)));
        }
      return false;
    }

  struct termios tty {};
  if (::tcgetattr (fd, &tty) == 0)
    {
      ::cfmakeraw (&tty);
      tty.c_cflag = (tty.c_cflag & ~CSIZE) | CS8 | CREAD | CLOCAL;
      tty.c_cflag &= ~(PARENB | CSTOPB | CRTSCTS | HUPCL);
      tty.c_cc[VMIN] = 0;
      tty.c_cc[VTIME] = 0;
      auto const spd = baudToSpeed (m_baud);
      ::cfsetispeed (&tty, spd);
      ::cfsetospeed (&tty, spd);
      ::tcsetattr (fd, TCSANOW, &tty);
    }

  ::tcflush (fd, TCIOFLUSH);
  m_fd = fd;
  qInfo () << "SerialTxSwitch: opened" << m_device << "at" << m_baud << "baud";
  return true;
#else
  if (error)
    {
      *error = QStringLiteral ("SerialTxSwitch is only implemented on Unix/Linux");
    }
  return false;
#endif
}

bool SerialTxSwitch::setTx (bool tx, QString * error)
{
  if (!isEnabled ())
    {
      return true;
    }

#ifdef Q_OS_UNIX
  if (m_fd < 0 && !openPort (error))
    {
      return false;
    }

  // Drop any stale unsolicited input before issuing command
  ::tcflush (m_fd, TCIFLUSH);

  char const payload[2] = {tx ? '1' : '0', '\n'};
  std::size_t written = 0;
  constexpr int kTimeoutMs = 1000;

  while (written < sizeof (payload))
    {
      struct pollfd pfd {m_fd, POLLOUT, 0};
      int pr = ::poll (&pfd, 1, kTimeoutMs);
      if (pr == 0)
        {
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX write timeout on %1 (cmd '%2')")
                         .arg (m_device, tx ? QStringLiteral ("1") : QStringLiteral ("0"));
            }
          return false;
        }
      if (pr < 0)
        {
          if (errno == EINTR) continue;
          auto const msg = QString::fromLocal8Bit (std::strerror (errno));
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX poll write error on %1: %2").arg (m_device, msg);
            }
          return false;
        }
      if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL))
        {
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX device %1 disconnected during write").arg (m_device);
            }
          return false;
        }
      ssize_t n = ::write (m_fd, payload + written, sizeof (payload) - written);
      if (n < 0)
        {
          if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) continue;
          auto const msg = QString::fromLocal8Bit (std::strerror (errno));
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX write error on %1: %2").arg (m_device, msg);
            }
          return false;
        }
      written += static_cast<std::size_t> (n);
    }

  auto const expected = tx ? QStringLiteral ("ACK 1") : QStringLiteral ("ACK 0");
  auto const cmdStr = tx ? QStringLiteral ("1") : QStringLiteral ("0");

  // Read one response line ending with '\n' within kTimeoutMs total
  QByteArray line;
  line.reserve (64);
  QElapsedTimer timer;
  timer.start ();

  while (true)
    {
      int const remainingMs = kTimeoutMs - static_cast<int> (timer.elapsed ());
      if (remainingMs <= 0)
        {
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX timeout waiting for '%1' on %2 (sent '%3', partial='%4')")
                         .arg (expected, m_device, cmdStr, QString::fromUtf8 (line).trimmed ());
            }
          return false;
        }
      struct pollfd pfd {m_fd, POLLIN, 0};
      int pr = ::poll (&pfd, 1, remainingMs);
      if (pr == 0)
        {
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX timeout waiting for '%1' on %2 (sent '%3', partial='%4')")
                         .arg (expected, m_device, cmdStr, QString::fromUtf8 (line).trimmed ());
            }
          return false;
        }
      if (pr < 0)
        {
          if (errno == EINTR) continue;
          auto const msg = QString::fromLocal8Bit (std::strerror (errno));
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX poll read error on %1: %2").arg (m_device, msg);
            }
          return false;
        }
      if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL))
        {
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX device %1 disconnected waiting for '%2'")
                         .arg (m_device, expected);
            }
          return false;
        }

      char ch = 0;
      ssize_t n = ::read (m_fd, &ch, 1);
      if (n < 0)
        {
          if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) continue;
          auto const msg = QString::fromLocal8Bit (std::strerror (errno));
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX read error on %1: %2").arg (m_device, msg);
            }
          return false;
        }
      if (n == 0)
        {
          closePort ();
          if (error)
            {
              *error = QStringLiteral ("Serial TX EOF waiting for '%1' on %2")
                         .arg (expected, m_device);
            }
          return false;
        }
      if (ch == '\n')
        {
          break;
        }
      if (ch != '\r')
        {
          line.append (ch);
          if (line.size () > 256)
            {
              closePort ();
              if (error)
                {
                  *error = QStringLiteral ("Serial TX response line too long on %1").arg (m_device);
                }
              return false;
            }
        }
    }

  auto const reply = QString::fromUtf8 (line).trimmed ();
  if (reply != expected)
    {
      if (error)
        {
          *error = QStringLiteral ("Serial TX bad reply on %1 (sent '%2'): got '%3', expected '%4'")
                     .arg (m_device, cmdStr, reply, expected);
        }
      return false;
    }

  m_txActive = tx;
  return true;
#else
  if (error)
    {
      *error = QStringLiteral ("SerialTxSwitch is only implemented on Unix/Linux");
    }
  return false;
#endif
}
