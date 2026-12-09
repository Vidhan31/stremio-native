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

    /// Logical `sourceSize` for an `image://` source of `logicalSize`
    /// layout pixels. Qt multiplies `sourceSize` by the device pixel
    /// ratio exactly once for scalable (including `image://`) formats
    /// before asking the provider, so QML must pass logical sizes. When
    /// `maxPhysicalPixels` > 0 the logical size is reduced so the
    /// resulting physical request (logical * clamped dpr) never exceeds
    /// the cap. Returns at least 1.
    Q_INVOKABLE int cappedLogicalSize(int logicalSize, qreal dpr, int maxPhysicalPixels = 0) const;
};

QString encodeMediaImageUrl(const QString& rawUrl);

} // namespace stremio::qt
