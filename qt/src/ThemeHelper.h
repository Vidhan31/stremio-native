#pragma once

#include <QColor>
#include <QObject>
#include <QString>
#include <QUrl>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class ThemeHelper final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

public:
    explicit ThemeHelper(QObject* parent = nullptr);

    Q_INVOKABLE QUrl iconUrl(const QString& name, const QColor& tintColor) const;
    Q_INVOKABLE QUrl mediaImageUrl(const QString& rawUrl) const;
};

QString encodeMediaImageUrl(const QString& rawUrl);

} // namespace stremio::qt
