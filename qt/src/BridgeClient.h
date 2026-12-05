#pragma once

#include <QObject>
#include <QString>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class BridgeClient final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(QString bridgeVersion READ bridgeVersion CONSTANT)
    Q_PROPERTY(QString rustTarget READ rustTarget CONSTANT)
    Q_PROPERTY(QString greeting READ greeting CONSTANT)
    Q_PROPERTY(QString lastPong READ lastPong NOTIFY lastPongChanged)

public:
    explicit BridgeClient(QObject* parent = nullptr);

    QString bridgeVersion() const;
    QString rustTarget() const;
    QString greeting() const;
    QString lastPong() const;

    Q_INVOKABLE QString ping(const QString& message);

signals:
    void lastPongChanged();

private:
    QString m_bridgeVersion;
    QString m_rustTarget;
    QString m_greeting;
    QString m_lastPong;
};

} // namespace stremio::qt
