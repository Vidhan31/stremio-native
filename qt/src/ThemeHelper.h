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

    Q_PROPERTY(bool systemReducedMotion READ systemReducedMotion NOTIFY systemReducedMotionChanged FINAL)
    Q_PROPERTY(bool systemHighContrast READ systemHighContrast NOTIFY systemHighContrastChanged FINAL)
    Q_PROPERTY(bool systemRightToLeft READ systemRightToLeft NOTIFY systemRightToLeftChanged FINAL)

public:
    explicit ThemeHelper(QObject* parent = nullptr);

    bool systemReducedMotion() const;
    bool systemHighContrast() const;
    bool systemRightToLeft() const;

    // AOT-safe screen-reader announcement: QML calls this instead of newer
    // attached Accessibility methods that qmlcachegen may not support yet.
    Q_INVOKABLE void announce(QObject* item, const QString& message, bool assertive = false) const;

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

signals:
    void systemReducedMotionChanged();
    void systemHighContrastChanged();
    void systemRightToLeftChanged();

private:
    bool m_systemReducedMotion = false;
    bool m_systemHighContrast = false;
    bool m_systemRightToLeft = false;
};

QString encodeMediaImageUrl(const QString& rawUrl);

} // namespace stremio::qt
