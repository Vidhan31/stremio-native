#include "BridgeClient.h"

#include "qt_bridge_cxx/lib.h"

namespace stremio::qt {

namespace {
QString fromRustString(const rust::String& value) {
    return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size()));
}
} // namespace

BridgeClient::BridgeClient(QObject* parent)
    : QObject(parent) {
    const auto info = stremio::bridge::bridge_info();
    m_bridgeVersion = fromRustString(info.version);
    m_rustTarget = fromRustString(info.target);
    m_greeting = fromRustString(info.greeting);
    m_lastPong = ping(QStringLiteral("Qt 6.12 ready"));
}

QString BridgeClient::bridgeVersion() const {
    return m_bridgeVersion;
}

QString BridgeClient::rustTarget() const {
    return m_rustTarget;
}

QString BridgeClient::greeting() const {
    return m_greeting;
}

QString BridgeClient::lastPong() const {
    return m_lastPong;
}

QString BridgeClient::ping(const QString& message) {
    const QByteArray utf8 = message.toUtf8();
    const rust::Str rustStr(utf8.constData(), static_cast<std::size_t>(utf8.size()));
    const QString reply = fromRustString(stremio::bridge::ping(rustStr));
    if (reply != m_lastPong) {
        m_lastPong = reply;
        emit lastPongChanged();
    }
    return reply;
}

} // namespace stremio::qt
