#include "StremioImageProvider.h"

#include "BridgeClient.h"
#include "StremioIconProvider.h"

#include <QBuffer>
#include <QImageReader>
#include <QMetaObject>
#include <QMutexLocker>
#include <QQmlEngine>
#include <QRunnable>
#include <QThread>
#include <QUrl>

#include <algorithm>
#include <utility>

namespace stremio::qt {

namespace {

/// Scales `source` down to `requestedSize` (aspect-preserving). Never
/// upscales: a source that already fits is returned unchanged.
QImage scaleIfRequested(const QImage& source, const QSize& requestedSize) {
    if (source.isNull() || requestedSize.width() < 0 || requestedSize.height() < 0) {
        return source;
    }
    const int targetW = requestedSize.width() > 0 ? requestedSize.width() : source.width();
    const int targetH = requestedSize.height() > 0 ? requestedSize.height() : source.height();
    if (targetW <= 0 || targetH <= 0) {
        return source;
    }
    QSize scaledSize = source.size().scaled(targetW, targetH, Qt::KeepAspectRatio);
    scaledSize.setWidth(std::max(1, scaledSize.width()));
    scaledSize.setHeight(std::max(1, scaledSize.height()));
    if (!scaledSize.isValid() || (scaledSize.width() >= source.width() && scaledSize.height() >= source.height())) {
        return source;
    }
    return source.scaled(scaledSize, Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
}

bool hasTransparentPixel(const QImage& image) {
    if (image.format() == QImage::Format_RGBA8888) {
        const int bytesPerLine = image.bytesPerLine();
        const auto* bits = image.constBits();
        for (int y = 0; y < image.height(); ++y) {
            const auto* row = bits + static_cast<std::size_t>(y) * static_cast<std::size_t>(bytesPerLine);
            for (int x = 0; x < image.width(); ++x) {
                if (row[static_cast<std::size_t>(x) * 4U + 3U] != 255) {
                    return true;
                }
            }
        }
        return false;
    }
    if (image.format() == QImage::Format_ARGB32 || image.format() == QImage::Format_ARGB32_Premultiplied) {
        // QImageReader returns these formats for common PNG decodes; scan
        // QRgb values directly instead of per-pixel pixelColor() calls.
        for (int y = 0; y < image.height(); ++y) {
            const auto* row = reinterpret_cast<const QRgb*>(image.constScanLine(y));
            for (int x = 0; x < image.width(); ++x) {
                if (qAlpha(row[x]) != 255) {
                    return true;
                }
            }
        }
        return false;
    }
    for (int y = 0; y < image.height(); ++y) {
        for (int x = 0; x < image.width(); ++x) {
            if (image.pixelColor(x, y).alpha() < 255) {
                return true;
            }
        }
    }
    return false;
}

/// Worker runnable: decodes one delivered payload on the pool, then posts
/// the result through the response's slot. The slot's mutex serialises
/// the post with response destruction on the reader thread: the worker
/// holds it while queueing delivery, and the queued lambda re-checks the
/// slot on the response's own thread before finishing. No lock is held
/// across `finishWithImage()`/`emit finished()`.
class DecodeRunnable final : public QRunnable {
public:
    DecodeRunnable(std::shared_ptr<ImageRequestRegistry> registry, std::shared_ptr<ResponseSlot> slot,
                   std::uint64_t requestId, QSize requestedSize, bool ok, bool encoded, std::uint32_t width,
                   std::uint32_t height, QByteArray data, QString error)
        : m_registry(std::move(registry))
        , m_slot(std::move(slot))
        , m_requestId(requestId)
        , m_requestedSize(requestedSize)
        , m_ok(ok)
        , m_encoded(encoded)
        , m_width(width)
        , m_height(height)
        , m_data(std::move(data))
        , m_error(std::move(error)) { }

    void run() override {
        {
            const QMutexLocker lock(&m_registry->mutex);
            if (m_registry->cancelled.erase(m_requestId) > 0) {
                return;
            }
            if (m_registry->detached) {
                return;
            }
        }

        QString error = m_error;
        QImage image;
        if (m_ok) {
            image = decodeDeliveredImage(m_ok, m_encoded, m_width, m_height, m_data, m_requestedSize, error);
        }
        if (!image.isNull()) {
            error.clear();
        } else if (error.isEmpty()) {
            error = QStringLiteral("Invalid image data");
        }

        const auto slot = m_slot;
        {
            // Holding the slot mutex across invokeMethod guarantees the
            // response cannot be destroyed mid-post: its destructor
            // nulls the slot under the same mutex. QueuedConnection only
            // schedules the lambda, so no lock is held across delivery.
            const QMutexLocker lock(&slot->mutex);
            if (slot->response == nullptr) {
                return;
            }
            QMetaObject::invokeMethod(
                slot->response,
                [slot, image = std::move(image), error]() mutable {
                    StremioImageResponse* response = nullptr;
                    {
                        const QMutexLocker slotLock(&slot->mutex);
                        response = slot->response;
                    }
                    if (response != nullptr) {
                        response->finishWithImage(std::move(image), error);
                    }
                },
                Qt::QueuedConnection);
        }
        {
            const QMutexLocker lock(&m_registry->mutex);
            m_registry->pending.remove(m_requestId);
        }
    }

private:
    std::shared_ptr<ImageRequestRegistry> m_registry;
    std::shared_ptr<ResponseSlot> m_slot;
    std::uint64_t m_requestId = 0;
    QSize m_requestedSize;
    bool m_ok = false;
    bool m_encoded = false;
    std::uint32_t m_width = 0;
    std::uint32_t m_height = 0;
    QByteArray m_data;
    QString m_error;
};

} // namespace

QImage toSceneGraphFormat(QImage image) {
    if (image.isNull()) {
        return image;
    }
    if (!image.hasAlphaChannel() || !hasTransparentPixel(image)) {
        return image.format() == QImage::Format_RGB32 ? image : image.convertToFormat(QImage::Format_RGB32);
    }
    return image.format() == QImage::Format_ARGB32_Premultiplied
               ? image
               : image.convertToFormat(QImage::Format_ARGB32_Premultiplied);
}

QImage decodeDeliveredImage(bool ok, bool encoded, std::uint32_t width, std::uint32_t height, const QByteArray& data,
                            const QSize& requestedSize, QString& error) {
    if (!ok) {
        if (error.isEmpty()) {
            error = QStringLiteral("Invalid image data");
        }
        return {};
    }

    QImage image;
    if (encoded) {
        QByteArray copy = data;
        QBuffer buffer(&copy);
        if (!buffer.open(QIODevice::ReadOnly)) {
            if (error.isEmpty()) {
                error = QStringLiteral("Invalid image data");
            }
            return {};
        }
        QImageReader reader(&buffer);
        reader.setAutoTransform(true);
        const QSize originalSize = reader.size();
        if (originalSize.isValid() && (requestedSize.width() > 0 || requestedSize.height() > 0)) {
            // Auto-transforms that swap axes (EXIF rotations/transposes)
            // flip width and height after decoding, so transpose the
            // requested bounds before computing the pre-transform scaled
            // size. Non-swapping transforms keep the requested bounds.
            // Every axis-swapping transform carries the Rotate90 bit
            // (Rotate90/270 and the mirrored/flipped rotate-90 variants).
            const bool transposed = reader.transformation().testFlag(QImageIOHandler::TransformationRotate90);
            const QSize bounds = transposed ? QSize(requestedSize.height(), requestedSize.width()) : requestedSize;
            QSize scaledSize;
            if (bounds.width() > 0 && bounds.height() > 0) {
                scaledSize = originalSize.scaled(bounds.width(), bounds.height(), Qt::KeepAspectRatio);
            } else if (bounds.width() > 0) {
                scaledSize = originalSize.scaled(bounds.width(), originalSize.height(), Qt::KeepAspectRatio);
            } else {
                scaledSize = originalSize.scaled(originalSize.width(), bounds.height(), Qt::KeepAspectRatio);
            }
            // Extreme aspect ratios can round an edge to zero; keep both
            // dimensions at least one pixel before handing them to Qt.
            scaledSize.setWidth(std::max(1, scaledSize.width()));
            scaledSize.setHeight(std::max(1, scaledSize.height()));
            // Decode-time scaling only: never ask the reader to upscale.
            if (scaledSize.isValid() &&
                (scaledSize.width() < originalSize.width() || scaledSize.height() < originalSize.height())) {
                reader.setScaledSize(scaledSize);
            }
        }
        image = reader.read();
        if (image.isNull() && error.isEmpty()) {
            error = reader.errorString();
            if (error.isEmpty()) {
                error = QStringLiteral("Invalid image data");
            }
        }
    } else {
        if (width == 0 || height == 0) {
            if (error.isEmpty()) {
                error = QStringLiteral("Invalid image data");
            }
            return {};
        }
        const std::size_t expectedBytes = static_cast<std::size_t>(width) * static_cast<std::size_t>(height) * 4U;
        if (static_cast<std::size_t>(data.size()) < expectedBytes) {
            error = QStringLiteral("Invalid RGBA buffer size");
            return {};
        }
        const QImage view(reinterpret_cast<const uchar*>(data.constData()), static_cast<int>(width),
                          static_cast<int>(height), static_cast<int>(width * 4U), QImage::Format_RGBA8888);
        // `copy()` so the image owns its pixels (the view aliases `data`),
        // then shrink without upscaling when a smaller size was requested.
        image = scaleIfRequested(view.copy(), requestedSize);
    }

    if (image.isNull()) {
        return image;
    }
    return toSceneGraphFormat(std::move(image));
}

StremioImageResponse::StremioImageResponse(std::shared_ptr<ImageRequestRegistry> registry, std::uint64_t requestId,
                                           const QSize& requestedSize, QString url)
    : m_registry(std::move(registry))
    , m_requestId(requestId)
    , m_requestedSize(requestedSize)
    , m_url(std::move(url)) {
    m_slot->response = this;
}

StremioImageResponse::~StremioImageResponse() {
    {
        const QMutexLocker lock(&m_slot->mutex);
        m_slot->response = nullptr;
    }
    if (m_registry && m_requestId != 0) {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->pending.remove(m_requestId);
        m_registry->cancelled.erase(m_requestId);
    }
}

QQuickTextureFactory* StremioImageResponse::textureFactory() const {
    QImage copy;
    {
        const QMutexLocker lock(&m_resultMutex);
        copy = m_image;
    }
    if (copy.isNull()) {
        return nullptr;
    }
    return QQuickTextureFactory::textureFactoryForImage(copy);
}

QString StremioImageResponse::errorString() const {
    const QMutexLocker lock(&m_resultMutex);
    return m_error;
}

void StremioImageResponse::cancel() {
    m_cancelled.store(true, std::memory_order_release);
    BridgeClient* bridge = nullptr;
    if (m_registry && m_requestId != 0) {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->pending.remove(m_requestId);
        m_registry->cancelled.insert(m_requestId);
        bridge = m_registry->bridge;
    }
    if (bridge != nullptr) {
        bridge->cancelImageAsync(m_requestId);
    }
    if (m_finished.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    {
        const QMutexLocker lock(&m_resultMutex);
        if (m_error.isEmpty()) {
            m_error = QStringLiteral("Cancelled");
        }
    }
    emit finished();
}

QSize StremioImageResponse::requestedSize() const {
    return m_requestedSize;
}

QString StremioImageResponse::url() const {
    return m_url;
}

bool StremioImageResponse::isCancelled() const {
    return m_cancelled.load(std::memory_order_acquire);
}

std::shared_ptr<ResponseSlot> StremioImageResponse::responseSlot() const {
    return m_slot;
}

void StremioImageResponse::finishWithImage(QImage image, QString error) {
    if (m_cancelled.load(std::memory_order_acquire)) {
        return;
    }
    if (m_finished.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    {
        const QMutexLocker lock(&m_resultMutex);
        m_image = std::move(image);
        m_error = std::move(error);
    }
    emit finished();
}

StremioImageProvider::StremioImageProvider(BridgeClient* bridge)
    : m_bridge(bridge)
    , m_registry(std::make_shared<ImageRequestRegistry>())
    , m_threadPool(std::make_unique<QThreadPool>()) {
    const int threadCount = std::clamp(QThread::idealThreadCount() / 2, 2, 4);
    m_threadPool->setMaxThreadCount(threadCount);
    {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->bridge = bridge;
    }
    if (bridge != nullptr) {
        bridge->setImageProvider(this);
    }
}

StremioImageProvider::~StremioImageProvider() {
    detach();
    m_threadPool->clear();
    m_threadPool->waitForDone();
}

void StremioImageProvider::setBridgeClient(BridgeClient* bridge) {
    m_bridge = bridge;
    {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->bridge = bridge;
    }
    if (bridge != nullptr) {
        bridge->setImageProvider(this);
    }
}

void StremioImageProvider::setAvatarImage(const QImage& image) {
    QImage converted = toSceneGraphFormat(image);
    const QMutexLocker lock(&m_registry->mutex);
    m_registry->avatarImage = std::move(converted);
}

void StremioImageProvider::detach() {
    QHash<std::uint64_t, StremioImageResponse*> remaining;
    {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->detached = true;
        m_registry->bridge = nullptr;
        remaining.swap(m_registry->pending);
    }
    for (auto* response : remaining) {
        if (response != nullptr) {
            const QPointer<StremioImageResponse> weakResponse(response);
            QMetaObject::invokeMethod(
                response,
                [weakResponse]() {
                    if (!weakResponse.isNull()) {
                        weakResponse->finishWithImage({}, QStringLiteral("Image provider detached"));
                    }
                },
                Qt::QueuedConnection);
        }
    }
}

QString StremioImageProvider::decodeImageUrl(const QString& id) {
    if (id.startsWith(QStringLiteral("b64/"))) {
        const QByteArray decoded = QByteArray::fromBase64(id.mid(4).toUtf8(), QByteArray::Base64UrlEncoding);
        return QString::fromUtf8(decoded);
    }
    return QUrl::fromPercentEncoding(id.toUtf8());
}

QQuickImageResponse* StremioImageProvider::requestImageResponse(const QString& id, const QSize& requestedSize) {
    if (id == QStringLiteral("avatar") || id.startsWith(QStringLiteral("avatar?"))) {
        QImage avatar;
        {
            const QMutexLocker lock(&m_registry->mutex);
            avatar = m_registry->avatarImage;
        }
        avatar = toSceneGraphFormat(scaleIfRequested(std::move(avatar), requestedSize));
        auto* response = new StremioImageResponse(m_registry, 0, requestedSize);
        const QPointer<StremioImageResponse> weakResponse(response);
        QMetaObject::invokeMethod(
            response,
            [weakResponse, avatar]() {
                if (weakResponse.isNull()) {
                    return;
                }
                if (avatar.isNull()) {
                    weakResponse->finishWithImage({}, QStringLiteral("No avatar image available"));
                } else {
                    weakResponse->finishWithImage(avatar, {});
                }
            },
            Qt::QueuedConnection);
        return response;
    }

    const QString url = decodeImageUrl(id);
    if (url.isEmpty() || m_bridge.isNull()) {
        auto* response = new StremioImageResponse(m_registry, 0, requestedSize);
        const QPointer<StremioImageResponse> weakResponse(response);
        QMetaObject::invokeMethod(
            response,
            [weakResponse]() {
                if (!weakResponse.isNull()) {
                    weakResponse->finishWithImage({}, QStringLiteral("Image URL or bridge unavailable"));
                }
            },
            Qt::QueuedConnection);
        return response;
    }

    const std::uint64_t requestId = m_nextRequestId.fetch_add(1, std::memory_order_relaxed);
    auto* response = new StremioImageResponse(m_registry, requestId, requestedSize, url);
    {
        const QMutexLocker lock(&m_registry->mutex);
        if (m_registry->detached) {
            const QPointer<StremioImageResponse> weakResponse(response);
            QMetaObject::invokeMethod(
                response,
                [weakResponse]() {
                    if (!weakResponse.isNull()) {
                        weakResponse->finishWithImage({}, QStringLiteral("Image provider detached"));
                    }
                },
                Qt::QueuedConnection);
            return response;
        }
        m_registry->pending.insert(requestId, response);
    }

    static const bool kQtSupportsWebp = QImageReader::supportedImageFormats().contains(QByteArrayLiteral("webp"));
    const int maxWidth = requestedSize.width() > 0 ? requestedSize.width() : 0;
    const int maxHeight = requestedSize.height() > 0 ? requestedSize.height() : 0;
    if (!m_bridge->requestImageAsync(requestId, url, maxWidth, maxHeight, kQtSupportsWebp)) {
        deliverResult(requestId, false, false, 0, 0, {}, QStringLiteral("Session runtime not started"));
    }

    return response;
}

void StremioImageProvider::deliverResult(std::uint64_t requestId, bool ok, bool encoded, std::uint32_t width,
                                         std::uint32_t height, const QByteArray& data, const QString& error) {
    const auto registry = m_registry;
    QSize requestedSize;
    std::shared_ptr<ResponseSlot> slot;
    {
        // Only the pending lookup happens under the registry lock; all
        // decoding/scaling/conversion runs on the worker pool below. The
        // worker hands the result back through the response's slot, and
        // the pending entry is dropped once the delivery is posted, so
        // cancel/detach/destruction in between simply drop the result.
        const QMutexLocker lock(&registry->mutex);
        const auto it = registry->pending.find(requestId);
        if (it == registry->pending.end()) {
            registry->cancelled.erase(requestId);
            return;
        }
        if (registry->detached) {
            registry->pending.erase(it);
            return;
        }
        requestedSize = it.value()->requestedSize();
        slot = it.value()->responseSlot();
    }

    auto* runnable =
        new DecodeRunnable(registry, slot, requestId, requestedSize, ok, encoded, width, height, data, error);
    m_threadPool->start(runnable);
}

StremioImageProvider* registerStremioImageProviders(QQmlEngine& engine) {
    auto* bridge = engine.singletonInstance<BridgeClient*>(QStringLiteral("Stremio"), QStringLiteral("BridgeClient"));
    auto* imageProvider = new StremioImageProvider(bridge);
    engine.addImageProvider(QStringLiteral("stremio"), imageProvider);
    engine.addImageProvider(QStringLiteral("icon"), new StremioIconProvider());
    return imageProvider;
}

} // namespace stremio::qt
