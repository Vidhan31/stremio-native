#include "ThemeHelper.h"

#include <QByteArray>
#include <QtMath>

#include <algorithm>

using namespace Qt::StringLiterals;

namespace stremio::qt {

ThemeHelper::ThemeHelper(QObject* parent)
    : QObject(parent) { }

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

int ThemeHelper::scaledPixels(int logicalSize, qreal dpr, int maxPixels) const {
    int px = qCeil(logicalSize * std::clamp(dpr, qreal(1.0), qreal(2.5)));
    if (maxPixels > 0) {
        px = std::min(px, maxPixels);
    }
    return std::max(1, px);
}

} // namespace stremio::qt
