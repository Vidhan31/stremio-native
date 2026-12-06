#pragma once

#include <QImage>
#include <QQuickImageProvider>
#include <QSize>
#include <QString>

namespace stremio::qt {

class StremioIconProvider final : public QQuickImageProvider {
public:
    StremioIconProvider();

    QImage requestImage(const QString& id, QSize* size, const QSize& requestedSize) override;
};

} // namespace stremio::qt
