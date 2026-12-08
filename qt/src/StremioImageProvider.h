#pragma once

#include <QImage>
#include <QMutex>
#include <QPointer>
#include <QQuickAsyncImageProvider>
#include <QSize>
#include <QString>

#include <atomic>
#include <cstdint>
#include <memory>

class QQmlEngine;

namespace stremio::qt {

class BridgeClient;
class StremioImageResponse;

struct ImageRequestRegistry {
    QMutex mutex;
    QHash<std::uint64_t, StremioImageResponse*> pending;
    QImage avatarImage;
    bool detached = false;
};

class StremioImageProvider final : public QQuickAsyncImageProvider {
public:
    explicit StremioImageProvider(BridgeClient* bridge = nullptr);
    ~StremioImageProvider() override;

    void setBridgeClient(BridgeClient* bridge);
    void setAvatarImage(const QImage& image);
    void detach();

    QQuickImageResponse* requestImageResponse(const QString& id, const QSize& requestedSize) override;

    void deliverResult(std::uint64_t requestId, bool ok, std::uint32_t width, std::uint32_t height,
                       const QByteArray& rgba, const QString& error);

private:
    static QString decodeImageUrl(const QString& id);

    QPointer<BridgeClient> m_bridge;
    std::shared_ptr<ImageRequestRegistry> m_registry;
    std::atomic<std::uint64_t> m_nextRequestId {1};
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
    int nextRetryDelayMs();
    bool isCancelled() const;
    void finishWithImage(QImage image, QString error);

private:
    std::shared_ptr<ImageRequestRegistry> m_registry;
    std::uint64_t m_requestId = 0;
    QSize m_requestedSize;
    QString m_url;
    std::atomic<int> m_retryCount {0};
    QImage m_image;
    QString m_error;
    std::atomic<bool> m_cancelled {false};
};

StremioImageProvider* registerStremioImageProviders(QQmlEngine& engine);

} // namespace stremio::qt
