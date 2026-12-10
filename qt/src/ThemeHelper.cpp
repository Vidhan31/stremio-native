#include "ThemeHelper.h"

#include <QAccessibilityHints>
#include <QAccessible>
#include <QAccessibleAnnouncementEvent>
#include <QByteArray>
#include <QGuiApplication>
#include <QStyleHints>
#include <QtMath>

#include <algorithm>

using namespace Qt::StringLiterals;

namespace stremio::qt {

namespace {

const QAccessibilityHints* accessibilityHints() {
    if (qGuiApp == nullptr || qGuiApp->styleHints() == nullptr) {
        return nullptr;
    }
    return qGuiApp->styleHints()->accessibility();
}

bool reducedMotionFromHints(const QAccessibilityHints* hints) {
    return hints != nullptr && hints->motionPreference() == Qt::MotionPreference::ReducedMotion;
}

bool highContrastFromHints(const QAccessibilityHints* hints) {
    return hints != nullptr && hints->contrastPreference() == Qt::ContrastPreference::HighContrast;
}

} // namespace

ThemeHelper::ThemeHelper(QObject* parent)
    : QObject(parent) {
    const QAccessibilityHints* hints = accessibilityHints();
    m_systemReducedMotion = reducedMotionFromHints(hints);
    m_systemHighContrast = highContrastFromHints(hints);
    m_systemRightToLeft = qGuiApp != nullptr && QGuiApplication::layoutDirection() == Qt::RightToLeft;
    if (qGuiApp != nullptr) {
        connect(qGuiApp, &QGuiApplication::layoutDirectionChanged, this, [this](Qt::LayoutDirection direction) {
            const bool rightToLeft = direction == Qt::RightToLeft;
            if (rightToLeft == m_systemRightToLeft) {
                return;
            }
            m_systemRightToLeft = rightToLeft;
            emit systemRightToLeftChanged();
        });
    }
    if (hints == nullptr) {
        return;
    }
    connect(hints, &QAccessibilityHints::motionPreferenceChanged, this, [this](Qt::MotionPreference preference) {
        const bool reducedMotion = preference == Qt::MotionPreference::ReducedMotion;
        if (reducedMotion == m_systemReducedMotion) {
            return;
        }
        m_systemReducedMotion = reducedMotion;
        emit systemReducedMotionChanged();
    });
    connect(hints, &QAccessibilityHints::contrastPreferenceChanged, this, [this](Qt::ContrastPreference preference) {
        const bool highContrast = preference == Qt::ContrastPreference::HighContrast;
        if (highContrast == m_systemHighContrast) {
            return;
        }
        m_systemHighContrast = highContrast;
        emit systemHighContrastChanged();
    });
}

bool ThemeHelper::systemReducedMotion() const {
    return m_systemReducedMotion;
}

bool ThemeHelper::systemHighContrast() const {
    return m_systemHighContrast;
}

bool ThemeHelper::systemRightToLeft() const {
    return m_systemRightToLeft;
}

void ThemeHelper::announce(QObject* item, const QString& message, bool assertive) const {
    if (item == nullptr || message.trimmed().isEmpty() || !QAccessible::isActive()) {
        return;
    }
    QAccessibleAnnouncementEvent event(item, message);
    event.setPoliteness(assertive ? QAccessible::AnnouncementPoliteness::Assertive
                                  : QAccessible::AnnouncementPoliteness::Polite);
    QAccessible::updateAccessibility(&event);
}

QUrl ThemeHelper::iconUrl(const QString& name, const QColor& tintColor) const {
    const QString trimmed = name.trimmed();
    if (trimmed.isEmpty()) {
        return {};
    }
    const QString hex = tintColor.isValid() ? tintColor.name(QColor::HexArgb).mid(1) : QStringLiteral("ffffffff");
    return QUrl(u"image://icon/%1?color=%2"_s.arg(trimmed, hex));
}

QString encodeMediaImageUrl(const QString& rawUrl) {
    const QString trimmed = rawUrl.trimmed();
    if (trimmed.isEmpty()) {
        return {};
    }
    const QByteArray encoded =
        trimmed.toUtf8().toBase64(QByteArray::Base64UrlEncoding | QByteArray::OmitTrailingEquals);
    return u"image://stremio/b64/%1"_s.arg(QString::fromLatin1(encoded));
}

QUrl ThemeHelper::mediaImageUrl(const QString& rawUrl) const {
    const QString url = encodeMediaImageUrl(rawUrl);
    return url.isEmpty() ? QUrl {} : QUrl(url);
}

int ThemeHelper::cappedLogicalSize(int logicalSize, qreal dpr, int maxPhysicalPixels) const {
    qreal logical = logicalSize;
    if (maxPhysicalPixels > 0) {
        logical = std::min(logical, maxPhysicalPixels / std::clamp(dpr, qreal(1.0), qreal(3.0)));
    }
    return std::max(1, qFloor(logical));
}

} // namespace stremio::qt
