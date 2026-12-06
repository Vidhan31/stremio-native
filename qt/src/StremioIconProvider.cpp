#include "StremioIconProvider.h"

#include <QByteArray>
#include <QColor>
#include <QFile>
#include <QPainter>
#include <QSvgRenderer>
#include <QUrlQuery>

using namespace Qt::StringLiterals;

namespace stremio::qt {

namespace {

bool isSafeIconName(const QString& name) {
    if (name.isEmpty()) {
        return false;
    }
    for (const QChar ch : name) {
        if (!ch.isLetterOrNumber() && ch != u'-' && ch != u'_') {
            return false;
        }
    }
    return true;
}

} // namespace

StremioIconProvider::StremioIconProvider()
    : QQuickImageProvider(QQuickImageProvider::Image) { }

QImage StremioIconProvider::requestImage(const QString& id, QSize* size, const QSize& requestedSize) {
    const qsizetype queryIdx = id.indexOf(u'?');
    const QString iconName = (queryIdx >= 0) ? id.left(queryIdx) : id;
    if (!isSafeIconName(iconName)) {
        if (size != nullptr) {
            *size = QSize();
        }
        return {};
    }

    QColor tintColor;
    if (queryIdx >= 0) {
        const QUrlQuery query(id.mid(queryIdx + 1));
        const QString hex = query.queryItemValue(u"color"_s);
        if (!hex.isEmpty()) {
            tintColor = QColor(u"#%1"_s.arg(hex));
        }
    }

    QFile file(u":/qt/qml/Stremio/assets/icons/%1.svg"_s.arg(iconName));
    if (!file.open(QIODevice::ReadOnly)) {
        if (size != nullptr) {
            *size = QSize();
        }
        return {};
    }

    QByteArray svgData = file.readAll();
    if (svgData.contains("currentColor")) {
        svgData.replace("currentColor", "#ffffff");
    }

    QSvgRenderer renderer(svgData);
    if (!renderer.isValid()) {
        if (size != nullptr) {
            *size = QSize();
        }
        return {};
    }

    QSize targetSize = requestedSize;
    if (!targetSize.isValid() || targetSize.isEmpty()) {
        targetSize = renderer.defaultSize();
        if (!targetSize.isValid() || targetSize.isEmpty()) {
            targetSize = QSize(32, 32);
        }
    } else if (targetSize.width() <= 0) {
        targetSize.setWidth(targetSize.height());
    } else if (targetSize.height() <= 0) {
        targetSize.setHeight(targetSize.width());
    }

    QImage image(targetSize, QImage::Format_ARGB32_Premultiplied);
    image.fill(Qt::transparent);

    {
        QPainter painter(&image);
        painter.setRenderHint(QPainter::Antialiasing, true);
        painter.setRenderHint(QPainter::SmoothPixmapTransform, true);
        renderer.render(&painter);

        if (tintColor.isValid()) {
            painter.setCompositionMode(QPainter::CompositionMode_SourceIn);
            painter.fillRect(image.rect(), tintColor);
        }
    }

    if (size != nullptr) {
        *size = image.size();
    }
    return image;
}

} // namespace stremio::qt
