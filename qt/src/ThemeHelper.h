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

    /// Physical pixel size for a `logicalSize` layout size at the given
    /// device pixel ratio (clamped to [1.0, 2.5]), optionally capped at
    /// `maxPixels` (0 = uncapped). Keeps QML `Image.sourceSize` bindings
    /// AOT-compilable and bounded to atlas-friendly sizes.
    Q_INVOKABLE int scaledPixels(int logicalSize, qreal dpr, int maxPixels = 0) const;
};

QString encodeMediaImageUrl(const QString& rawUrl);

} // namespace stremio::qt
