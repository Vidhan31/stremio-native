#pragma once

#include <QByteArray>
#include <QImage>
#include <QMutex>
#include <QPointer>
#include <QQuickAsyncImageProvider>
#include <QSize>
#include <QString>
#include <QThreadPool>

#include <atomic>
#include <cstdint>
#include <memory>
#include <unordered_set>

class QQmlEngine;

namespace stremio::qt {

class BridgeClient;
class StremioImageResponse;

struct ImageRequestRegistry {
    QMutex mutex;
    QHash<std::uint64_t, StremioImageResponse*> pending;
    /// Request ids cancelled via `StremioImageResponse::cancel()`; the
    /// decode worker checks this before starting (and delivery erases
    /// entries for ids that were cancelled before any result arrived).
    std::unordered_set<std::uint64_t> cancelled;
    QImage avatarImage;
    bool detached = false;
    /// Owning bridge, used by responses to forward cancellation to Rust.
    BridgeClient* bridge = nullptr;
};

class StremioImageProvider final : public QQuickAsyncImageProvider {
public:
    explicit StremioImageProvider(BridgeClient* bridge = nullptr);
    ~StremioImageProvider() override;

    void setBridgeClient(BridgeClient* bridge);
    void setAvatarImage(const QImage& image);
    void detach();

    QQuickImageResponse* requestImageResponse(const QString& id, const QSize& requestedSize) override;

    /// Hands a fetched result to the decode worker pool. When `encoded`
    /// is true, `data` holds compressed bytes for `QImageReader`; otherwise
    /// it holds RGBA8888 pixels at `width` x `height`.
    void deliverResult(std::uint64_t requestId, bool ok, bool encoded, std::uint32_t width, std::uint32_t height,
                       const QByteArray& data, const QString& error);

private:
    static QString decodeImageUrl(const QString& id);

    QPointer<BridgeClient> m_bridge;
    std::shared_ptr<ImageRequestRegistry> m_registry;
    std::unique_ptr<QThreadPool> m_threadPool;
    std::atomic<std::uint64_t> m_nextRequestId {1};
};

/// Converts `image` to a format hitting `QQuickDefaultTextureFactory`'s
/// zero-conversion fast path: opaque images become `Format_RGB32`
/// (alpha-free, so the scene graph can batch them as opaque), transparent
/// images become `Format_ARGB32_Premultiplied`.
QImage toSceneGraphFormat(QImage image);

/// Decodes a delivered image payload on the calling (worker) thread:
/// compressed bytes go through `QImageReader` with decode-time scaling to
/// `requestedSize` (never upscaled); raw RGBA is wrapped, copied, and
/// scaled down only. The result is converted with `toSceneGraphFormat()`.
/// On failure returns a null image and sets `error` when it was empty.
QImage decodeDeliveredImage(bool ok, bool encoded, std::uint32_t width, std::uint32_t height, const QByteArray& data,
                            const QSize& requestedSize, QString& error);

/// Hand-off cell between decode workers and a response. The response
/// lives on Qt's QQuickPixmapReader thread while workers run on the
/// pool, so delivery goes through this slot: the destructor nulls
/// `response` under `mutex`, and the delivery lambda re-checks it under
/// the same mutex on the response's own thread before finishing.
struct ResponseSlot {
    QMutex mutex;
    StremioImageResponse* response = nullptr;
};

class StremioImageResponse final : public QQuickImageResponse {
    Q_OBJECT

public:
    StremioImageResponse(std::shared_ptr<ImageRequestRegistry> registry, std::uint64_t requestId,
                         const QSize& requestedSize, QString url = {});
    ~StremioImageResponse() override;

    QQuickTextureFactory* textureFactory() const override;
    QString errorString() const override;
    void cancel() override;

    QSize requestedSize() const;
    QString url() const;
    bool isCancelled() const;
    void finishWithImage(QImage image, QString error);
    std::shared_ptr<ResponseSlot> responseSlot() const;

private:
    std::shared_ptr<ImageRequestRegistry> m_registry;
    std::shared_ptr<ResponseSlot> m_slot = std::make_shared<ResponseSlot>();
    std::uint64_t m_requestId = 0;
    QSize m_requestedSize;
    QString m_url;
    /// Guards `m_image`/`m_error` between the finishing thread and the
    /// texture/error readers on other threads.
    mutable QMutex m_resultMutex;
    QImage m_image;
    QString m_error;
    std::atomic<bool> m_cancelled {false};
    /// Set exactly once by whichever of `cancel()` / `finishWithImage()`
    /// wins the race, guaranteeing `finished()` fires at most once.
    std::atomic<bool> m_finished {false};
};

StremioImageProvider* registerStremioImageProviders(QQmlEngine& engine);

} // namespace stremio::qt
