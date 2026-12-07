#ifndef SERIAL_TX_SWITCH_HPP__
#define SERIAL_TX_SWITCH_HPP__

#include <QString>

class SerialTxSwitch
{
public:
  SerialTxSwitch () = default;
  ~SerialTxSwitch ();

  SerialTxSwitch (SerialTxSwitch const&) = delete;
  SerialTxSwitch& operator= (SerialTxSwitch const&) = delete;

  bool configure (QString const& device, int baud = 115200, QString * error = nullptr);
  void disable ();

  bool isEnabled () const { return !m_device.isEmpty (); }
  bool isTxActive () const { return m_txActive; }
  QString device () const { return m_device; }
  int baud () const { return m_baud; }

  /// Sends "1\n" (tx=true) expecting "ACK 1", or "0\n" (tx=false) expecting "ACK 0".
  /// Returns false and fills *error on any open/write/read/timeout/protocol error.
  bool setTx (bool tx, QString * error = nullptr);

private:
  bool openPort (QString * error);
  void closePort ();

  QString m_device;
  int m_baud {115200};
  int m_fd {-1};
  bool m_txActive {false};
};

#endif // SERIAL_TX_SWITCH_HPP__
