#include "StremioImageProvider.h"

#include "BridgeClient.h"
#include "StremioIconProvider.h"

#include <QByteArray>
#include <QMetaObject>
#include <QMutexLocker>
#include <QQmlEngine>
#include <QTimer>
#include <QUrl>

#include <cstring>

namespace stremio::qt {

namespace {

QImage scaleIfRequested(const QImage& source, const QSize& requestedSize) {
    if (source.isNull() || !requestedSize.isValid()) {
        return source;
    }
    const int targetW = requestedSize.width() > 0 ? requestedSize.width() : source.width();
    const int targetH = requestedSize.height() > 0 ? requestedSize.height() : source.height();
    if (targetW <= 0 || targetH <= 0) {
        return source;
    }
    return source.scaled(targetW, targetH, Qt::KeepAspectRatio, Qt::SmoothTransformation);
}

} // namespace

StremioImageResponse::StremioImageResponse(std::shared_ptr<ImageRequestRegistry> registry, std::uint64_t requestId,
                                           const QSize& requestedSize, QString url)
    : m_registry(std::move(registry))
    , m_requestId(requestId)
    , m_requestedSize(requestedSize)
    , m_url(std::move(url)) { }

StremioImageResponse::~StremioImageResponse() {
    if (m_registry && m_requestId != 0) {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->pending.remove(m_requestId);
    }
}

QQuickTextureFactory* StremioImageResponse::textureFactory() const {
    if (m_image.isNull()) {
        return nullptr;
    }
    return QQuickTextureFactory::textureFactoryForImage(m_image);
}

QString StremioImageResponse::errorString() const {
    return m_error;
}

void StremioImageResponse::cancel() {
    m_cancelled.store(true, std::memory_order_release);
    if (m_registry && m_requestId != 0) {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->pending.remove(m_requestId);
    }
    m_error = QStringLiteral("Cancelled");
    emit finished();
}

QSize StremioImageResponse::requestedSize() const {
    return m_requestedSize;
}

QString StremioImageResponse::url() const {
    return m_url;
}

int StremioImageResponse::nextRetryDelayMs() {
    const int retry = m_retryCount.fetch_add(1, std::memory_order_acq_rel);
    if (retry >= 3) {
        return 0;
    }
    return 2500 * (1 << retry);
}

bool StremioImageResponse::isCancelled() const {
    return m_cancelled.load(std::memory_order_acquire);
}

void StremioImageResponse::finishWithImage(QImage image, QString error) {
    if (m_cancelled.load(std::memory_order_acquire)) {
        return;
    }
    m_image = std::move(image);
    m_error = std::move(error);
    emit finished();
}

StremioImageProvider::StremioImageProvider(BridgeClient* bridge)
    : m_bridge(bridge)
    , m_registry(std::make_shared<ImageRequestRegistry>()) {
    if (bridge != nullptr) {
        bridge->setImageProvider(this);
    }
}

StremioImageProvider::~StremioImageProvider() {
    detach();
}

void StremioImageProvider::setBridgeClient(BridgeClient* bridge) {
    m_bridge = bridge;
    if (bridge != nullptr) {
        bridge->setImageProvider(this);
    }
}

void StremioImageProvider::setAvatarImage(const QImage& image) {
    const QMutexLocker lock(&m_registry->mutex);
    m_registry->avatarImage = image;
}

void StremioImageProvider::detach() {
    QHash<std::uint64_t, StremioImageResponse*> remaining;
    {
        const QMutexLocker lock(&m_registry->mutex);
        m_registry->detached = true;
        remaining.swap(m_registry->pending);
    }
    for (auto* response : remaining) {
        if (response != nullptr) {
            QPointer<StremioImageResponse> weakResponse(response);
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
            avatar = scaleIfRequested(m_registry->avatarImage, requestedSize);
        }
        auto* response = new StremioImageResponse(m_registry, 0, requestedSize);
        QMetaObject::invokeMethod(
            response,
            [response, avatar]() {
                if (avatar.isNull()) {
                    response->finishWithImage({}, QStringLiteral("No avatar image available"));
                } else {
                    response->finishWithImage(avatar, {});
                }
            },
            Qt::QueuedConnection);
        return response;
    }

    const QString url = decodeImageUrl(id);
    if (url.isEmpty() || m_bridge.isNull()) {
        auto* response = new StremioImageResponse(m_registry, 0, requestedSize);
        QMetaObject::invokeMethod(
            response,
            [response]() { response->finishWithImage({}, QStringLiteral("Image URL or bridge unavailable")); },
            Qt::QueuedConnection);
        return response;
    }

    const std::uint64_t requestId = m_nextRequestId.fetch_add(1, std::memory_order_relaxed);
    auto* response = new StremioImageResponse(m_registry, requestId, requestedSize, url);
    {
        const QMutexLocker lock(&m_registry->mutex);
        if (m_registry->detached) {
            QMetaObject::invokeMethod(
                response, [response]() { response->finishWithImage({}, QStringLiteral("Image provider detached")); },
                Qt::QueuedConnection);
            return response;
        }
        m_registry->pending.insert(requestId, response);
    }

    if (!m_bridge->requestImageAsync(requestId, url)) {
        deliverResult(requestId, false, 0, 0, {}, QStringLiteral("Session runtime not started"));
    }

    return response;
}

void StremioImageProvider::deliverResult(std::uint64_t requestId, bool ok, std::uint32_t width, std::uint32_t height,
                                         const QByteArray& rgba, const QString& error) {
    QImage decoded;
    QString errMsg = error;
    if (ok && width > 0 && height > 0) {
        const std::size_t expectedBytes = static_cast<std::size_t>(width) * static_cast<std::size_t>(height) * 4U;
        if (static_cast<std::size_t>(rgba.size()) >= expectedBytes) {
            QImage view(reinterpret_cast<const uchar*>(rgba.constData()), static_cast<int>(width),
                        static_cast<int>(height), static_cast<int>(width * 4U), QImage::Format_RGBA8888);
            decoded = view.copy();
        } else {
            errMsg = QStringLiteral("Invalid RGBA buffer size");
        }
    }

    const QMutexLocker lock(&m_registry->mutex);
    auto* response = m_registry->pending.value(requestId);
    if (response == nullptr) {
        return;
    }
    if (decoded.isNull() && errMsg.isEmpty()) {
        errMsg = QStringLiteral("Invalid image data");
    }
    const int retryDelayMs = decoded.isNull() ? response->nextRetryDelayMs() : 0;
    if (retryDelayMs > 0 && !m_registry->detached) {
        const QPointer<StremioImageResponse> weakResponse(response);
        const QPointer<BridgeClient> weakBridge(m_bridge);
        const auto registry = m_registry;
        const QString url = response->url();
        QTimer::singleShot(retryDelayMs, response, [weakResponse, weakBridge, registry, requestId, url]() {
            if (weakResponse.isNull() || weakResponse->isCancelled()) {
                return;
            }
            {
                const QMutexLocker registryLock(&registry->mutex);
                if (registry->detached || registry->pending.value(requestId) != weakResponse.data()) {
                    return;
                }
            }
            if (!weakBridge.isNull() && weakBridge->requestImageAsync(requestId, url)) {
                return;
            }
            {
                const QMutexLocker registryLock(&registry->mutex);
                if (registry->pending.value(requestId) == weakResponse.data()) {
                    registry->pending.remove(requestId);
                }
            }
            weakResponse->finishWithImage({}, QStringLiteral("Image retry unavailable"));
        });
        return;
    }
    m_registry->pending.remove(requestId);
    QImage scaled = scaleIfRequested(decoded, response->requestedSize());
    QPointer<StremioImageResponse> weakResponse(response);
    QMetaObject::invokeMethod(
        response,
        [weakResponse, scaled = std::move(scaled), errMsg]() mutable {
            if (!weakResponse.isNull()) {
                weakResponse->finishWithImage(std::move(scaled), errMsg);
            }
        },
        Qt::QueuedConnection);
}

StremioImageProvider* registerStremioImageProviders(QQmlEngine& engine) {
    auto* bridge = engine.singletonInstance<BridgeClient*>(QStringLiteral("Stremio"), QStringLiteral("BridgeClient"));
    auto* imageProvider = new StremioImageProvider(bridge);
    engine.addImageProvider(QStringLiteral("stremio"), imageProvider);
    engine.addImageProvider(QStringLiteral("icon"), new StremioIconProvider());
    return imageProvider;
}

} // namespace stremio::qt
