#include "AddonsController.h"
#include "AuthController.h"
#include "BoardController.h"
#include "BridgeClient.h"
#include "CalendarController.h"
#include "ContentSettingsController.h"
#include "DetailsController.h"
#include "DiscoverController.h"
#include "LibraryController.h"
#include "MediaCardListModel.h"
#include "NavigationState.h"
#include "ProfilePickerController.h"
#include "SearchController.h"
#include "SettingsController.h"
#include "StremioIconProvider.h"
#include "StremioImageProvider.h"
#include "ThemeHelper.h"
#include "qt_bridge_cxx/lib.h"

#include <QAccessibilityHints>
#include <QBuffer>
#include <QColor>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QMutexLocker>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickTextureFactory>
#include <QQuickWindow>
#include <QScopedPointer>
#include <QSignalSpy>
#include <QStyleHints>
#include <QTcpServer>
#include <QTcpSocket>
#include <QTemporaryDir>
#include <QUrl>
#include <QtTest/QTest>

#include <clocale>
#include <cstdio>
#include <exception>
#include <limits>
#include <memory>

Q_IMPORT_QML_PLUGIN(StremioPlugin)

namespace {

QQuickWindow* createMainWindow(QQmlEngine& engine, QScopedPointer<QObject>& owner) {
    QQmlComponent component(&engine, QUrl(QStringLiteral("qrc:/qt/qml/Stremio/Main.qml")));
    if (!component.isReady()) {
        qWarning().noquote() << component.errorString();
        return nullptr;
    }
    owner.reset(component.create());
    return qobject_cast<QQuickWindow*>(owner.data());
}

} // namespace

class BridgeSmokeTest final : public QObject {
    Q_OBJECT

private slots:
    void initTestCase() { std::setlocale(LC_NUMERIC, "C"); }

    void themeHelperCappedLogicalSizeCapsPhysicalRequest() {
        stremio::qt::ThemeHelper helper;
        // Qt multiplies sourceSize by the device pixel ratio once for
        // image:// URLs, so the helper returns logical sizes and only
        // shrinks them when logical * dpr would exceed the physical cap.
        QCOMPARE(helper.cappedLogicalSize(100, 1.0), 100);
        QCOMPARE(helper.cappedLogicalSize(100, 2.0), 100);
        QCOMPARE(helper.cappedLogicalSize(100, 2.0, 512), 100);
        // 400 logical at 2x would request 800 physical; cap holds it to 512.
        QCOMPARE(helper.cappedLogicalSize(400, 2.0, 512), 256);
        // Ratio clamped to 3.0 for the cap computation.
        QCOMPARE(helper.cappedLogicalSize(400, 3.0, 512), 170);
        QCOMPARE(helper.cappedLogicalSize(400, 4.0, 512), 170);
        // Ratio clamped to 1.0 at the low end.
        QCOMPARE(helper.cappedLogicalSize(400, 0.5, 512), 400);
        // Degenerate sizes still yield a usable 1px request.
        QCOMPARE(helper.cappedLogicalSize(0, 2.0, 512), 1);
    }

    void themeHelperMirrorsOsAccessibilityHintsAndAnnouncesSafely() {
        // Expected values come from the OS hints exposed by Qt, not from
        // ThemeHelper itself: a hardcoded `false` mirror fails this test
        // whenever the platform requests reduced motion / high contrast.
        QVERIFY(QGuiApplication::instance() != nullptr);
        QVERIFY(QGuiApplication::styleHints() != nullptr);
        const QAccessibilityHints* hints = QGuiApplication::styleHints()->accessibility();
        QVERIFY(hints != nullptr);

        stremio::qt::ThemeHelper helper;
        QCOMPARE(helper.systemReducedMotion(), hints->motionPreference() == Qt::MotionPreference::ReducedMotion);
        QCOMPARE(helper.systemHighContrast(), hints->contrastPreference() == Qt::ContrastPreference::HighContrast);
        QCOMPARE(helper.property("systemReducedMotion").toBool(), helper.systemReducedMotion());
        QCOMPARE(helper.property("systemHighContrast").toBool(), helper.systemHighContrast());
        QCOMPARE(helper.systemRightToLeft(), QGuiApplication::layoutDirection() == Qt::RightToLeft);
        QCOMPARE(helper.property("systemRightToLeft").toBool(), helper.systemRightToLeft());

        // announce() must be a safe no-op for null targets and blank
        // messages. Under the offscreen test platform no screen reader is
        // active, so delivery itself cannot be observed here; this pins
        // the no-crash contract QML relies on.
        QObject announceTarget;
        helper.announce(nullptr, QStringLiteral("Library updated"));
        helper.announce(nullptr, QStringLiteral("Library updated"), true);
        helper.announce(&announceTarget, QString());
        helper.announce(&announceTarget, QStringLiteral("   "));
        helper.announce(&announceTarget, QStringLiteral("Library updated"));
        helper.announce(&announceTarget, QStringLiteral("Library updated"), true);
    }

    void imageProviderDecodesScalesAndCancelsSafely() {
        using namespace stremio::qt;

        const auto encodePng = [](const QImage& image) {
            QBuffer buffer;
            if (!buffer.open(QIODevice::WriteOnly) || !image.save(&buffer, "PNG")) {
                return QByteArray {};
            }
            return buffer.data();
        };

        // Opaque PNG -> Format_RGB32 (QQuickDefaultTextureFactory fast path,
        // no alpha channel so the scene graph can batch it as opaque).
        {
            QImage opaque(16, 16, QImage::Format_RGBA8888);
            opaque.fill(QColor(200, 30, 30, 255));
            QString error;
            const QImage decoded = decodeDeliveredImage(true, true, 0, 0, encodePng(opaque), QSize(16, 16), error);
            QVERIFY2(!decoded.isNull(), qPrintable(error));
            QVERIFY(decoded.format() == QImage::Format_RGB32);
            QCOMPARE(decoded.size(), QSize(16, 16));
        }

        // PNG with real transparency -> Format_ARGB32_Premultiplied.
        {
            QImage translucent(16, 16, QImage::Format_RGBA8888);
            translucent.fill(QColor(30, 200, 30, 128));
            QString error;
            const QImage decoded = decodeDeliveredImage(true, true, 0, 0, encodePng(translucent), QSize(16, 16), error);
            QVERIFY2(!decoded.isNull(), qPrintable(error));
            QVERIFY(decoded.format() == QImage::Format_ARGB32_Premultiplied);
        }

        // Decode-time scaling shrinks to the requested size but never upscales.
        {
            QImage poster(64, 64, QImage::Format_RGBA8888);
            poster.fill(QColor(30, 30, 200, 255));
            const QByteArray png = encodePng(poster);

            QString error;
            const QImage shrunk = decodeDeliveredImage(true, true, 0, 0, png, QSize(16, 16), error);
            QVERIFY2(!shrunk.isNull(), qPrintable(error));
            QCOMPARE(shrunk.size(), QSize(16, 16));

            const QImage unscaled = decodeDeliveredImage(true, true, 0, 0, png, QSize(512, 512), error);
            QVERIFY2(!unscaled.isNull(), qPrintable(error));
            QCOMPARE(unscaled.size(), QSize(64, 64));
        }

        // EXIF orientation that swaps axes: the requested bounds must be
        // transposed before computing the pre-transform scaled size, so a
        // width-only request scales the displayed (rotated) image.
        {
            const auto encodeJpegWithOrientation = [](const QImage& image, int orientation) {
                QBuffer buffer;
                if (!buffer.open(QIODevice::WriteOnly) || !image.save(&buffer, "JPEG")) {
                    return QByteArray {};
                }
                const QByteArray jpeg = buffer.data();
                if (jpeg.size() < 2) {
                    return QByteArray {};
                }
                QByteArray exifPayload;
                exifPayload.append("Exif\0\0", 6);
                const int tiffBytes[] = {0x49, 0x49, 0x2A, 0x00, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0};
                for (const int byte : tiffBytes) {
                    exifPayload.append(static_cast<char>(byte));
                }
                exifPayload.append(static_cast<char>(orientation & 0xFF));
                exifPayload.append(static_cast<char>((orientation >> 8) & 0xFF));
                exifPayload.append(static_cast<char>(0));
                exifPayload.append(static_cast<char>(0));
                exifPayload.append(static_cast<char>(0));
                exifPayload.append(static_cast<char>(0));
                exifPayload.append(static_cast<char>(0));
                exifPayload.append(static_cast<char>(0));
                const int segmentLength = 2 + exifPayload.size();
                QByteArray segment;
                segment.append(static_cast<char>(0xFF));
                segment.append(static_cast<char>(0xE1));
                segment.append(static_cast<char>((segmentLength >> 8) & 0xFF));
                segment.append(static_cast<char>(segmentLength & 0xFF));
                segment.append(exifPayload);
                QByteArray result = jpeg.left(2);
                result.append(segment);
                result.append(jpeg.mid(2));
                return result;
            };

            // Stored 8x4, EXIF orientation 6 (rotate 90 CW): displayed 4x8.
            QImage stored(8, 4, QImage::Format_RGBA8888);
            stored.fill(QColor(200, 30, 30, 255));
            const QByteArray jpeg = encodeJpegWithOrientation(stored, 6);
            QVERIFY(!jpeg.isEmpty());

            QString error;
            const QImage widthOnly = decodeDeliveredImage(true, true, 0, 0, jpeg, QSize(2, 0), error);
            QVERIFY2(!widthOnly.isNull(), qPrintable(error));
            QCOMPARE(widthOnly.size(), QSize(2, 4));

            // Larger than the displayed size: never upscale, full frame.
            const QImage unscaled = decodeDeliveredImage(true, true, 0, 0, jpeg, QSize(6, 0), error);
            QVERIFY2(!unscaled.isNull(), qPrintable(error));
            QCOMPARE(unscaled.size(), QSize(4, 8));
        }

        // Extreme aspect ratios must not round a scaled edge down to zero.
        {
            QImage wide(64, 1, QImage::Format_RGBA8888);
            wide.fill(QColor(30, 30, 200, 255));
            QString error;
            const QImage shrunk = decodeDeliveredImage(true, true, 0, 0, encodePng(wide), QSize(2, 2), error);
            QVERIFY2(!shrunk.isNull(), qPrintable(error));
            QCOMPARE(shrunk.size(), QSize(2, 1));
        }

        // Raw RGBA fallback (e.g. WebP decoded in Rust): opaque -> RGB32,
        // transparent -> ARGB32_Premultiplied.
        {
            QByteArray rgba;
            rgba.resize(2 * 2 * 4);
            for (int i = 0; i < 4; ++i) {
                rgba[i * 4 + 0] = static_cast<char>(200);
                rgba[i * 4 + 1] = static_cast<char>(10);
                rgba[i * 4 + 2] = static_cast<char>(10);
                rgba[i * 4 + 3] = static_cast<char>(255);
            }
            QString error;
            const QImage opaque = decodeDeliveredImage(true, false, 2, 2, rgba, QSize(2, 2), error);
            QVERIFY2(!opaque.isNull(), qPrintable(error));
            QVERIFY(opaque.format() == QImage::Format_RGB32);

            rgba[3] = static_cast<char>(0);
            const QImage transparent = decodeDeliveredImage(true, false, 2, 2, rgba, QSize(2, 2), error);
            QVERIFY2(!transparent.isNull(), qPrintable(error));
            QVERIFY(transparent.format() == QImage::Format_ARGB32_Premultiplied);
        }

        // Invalid encoded payloads fail cleanly instead of crashing.
        {
            QString error;
            const QImage decoded = decodeDeliveredImage(true, true, 0, 0, QByteArrayLiteral("not an image"), {}, error);
            QVERIFY(decoded.isNull());
            QVERIFY(!error.isEmpty());
        }

        // cancel() emits finished() exactly once, and a late
        // finishWithImage() after cancel cannot emit a second time.
        {
            auto registry = std::make_shared<ImageRequestRegistry>();
            auto* response = new StremioImageResponse(registry, 4242, QSize(10, 10),
                                                      QStringLiteral("https://example.com/poster.jpg"));
            {
                const QMutexLocker lock(&registry->mutex);
                registry->pending.insert(4242, response);
            }
            QSignalSpy finishedSpy(response, &QQuickImageResponse::finished);

            response->cancel();
            QCOMPARE(finishedSpy.count(), 1);
            QCOMPARE(response->errorString(), QStringLiteral("Cancelled"));
            QVERIFY(response->isCancelled());

            response->cancel();
            response->finishWithImage(QImage(10, 10, QImage::Format_RGB32), {});
            QCOMPARE(finishedSpy.count(), 1);

            // Destruction nulls the delivery slot so a worker finishing
            // after this point cannot dereference the freed response.
            const auto slot = response->responseSlot();
            delete response;
            const QMutexLocker slotLock(&slot->mutex);
            QVERIFY(slot->response == nullptr);
        }

        // finishWithImage() winning the race keeps its result: a later
        // cancel() must not emit finished() again or overwrite the error.
        {
            auto registry = std::make_shared<ImageRequestRegistry>();
            auto* response =
                new StremioImageResponse(registry, 4343, QSize(10, 10), QStringLiteral("https://example.com/a.jpg"));
            QSignalSpy finishedSpy(response, &QQuickImageResponse::finished);

            response->finishWithImage(QImage(10, 10, QImage::Format_RGB32), {});
            QCOMPARE(finishedSpy.count(), 1);

            response->cancel();
            QCOMPARE(finishedSpy.count(), 1);
            QVERIFY(response->errorString().isEmpty());
            delete response;
        }
    }

    void connectsToRustAndRoundTripsPing() {
        stremio::qt::BridgeClient client;
        QVERIFY(!client.bridgeVersion().isEmpty());
        QVERIFY(!client.rustTarget().isEmpty());
        QVERIFY(client.greeting().contains(QStringLiteral("CXX")));

        const QString reply = client.ping(QStringLiteral("qt-ctest"));
        QCOMPARE(reply, QStringLiteral("Rust pong: qt-ctest"));
        QCOMPARE(client.lastPong(), reply);
    }

    void bootsAppSessionAndDefersShutdownUntilAfterWindowCloses() {
        QTemporaryDir dataHome;
        QVERIFY(dataHome.isValid());
        const QString isolatedRoot = dataHome.filePath(QStringLiteral("stremio-native"));
        QVERIFY(qputenv("STREMIO_DATA_DIR", isolatedRoot.toUtf8()));
        QVERIFY(qputenv("XDG_DATA_HOME", dataHome.path().toUtf8()));

        QQmlEngine engine;
        auto* imageProvider = stremio::qt::registerStremioImageProviders(engine);
        auto* client = engine.singletonInstance<stremio::qt::BridgeClient*>(QStringLiteral("Stremio"),
                                                                            QStringLiteral("BridgeClient"));
        QVERIFY(client != nullptr);

        {
            QScopedPointer<QObject> mainOwner;
            QQuickWindow* window = createMainWindow(engine, mainOwner);
            QVERIFY(window != nullptr);

            auto* auth = engine.singletonInstance<stremio::qt::AuthController*>(QStringLiteral("Stremio"),
                                                                                QStringLiteral("AuthController"));
            auto* nav = engine.singletonInstance<stremio::qt::NavigationState*>(QStringLiteral("Stremio"),
                                                                                QStringLiteral("NavigationState"));
            QVERIFY(auth != nullptr);
            QVERIFY(nav != nullptr);

            QSignalSpy loadingSpy(client, &stremio::qt::BridgeClient::loadingChanged);

            // Resize while AppSession startup is still in flight; must not surface "session is not active".
            window->setWidth(1320);

            QTRY_VERIFY_WITH_TIMEOUT(client->sessionReady(), 20000);
            QVERIFY2(client->sessionError().isEmpty(), qPrintable(client->sessionError()));
            QTRY_VERIFY_WITH_TIMEOUT(!client->loading(), 5000);
            QVERIFY(client->loadingUiThreadVerified());
            QVERIFY(loadingSpy.count() >= 1);
            QTRY_VERIFY_WITH_TIMEOUT(auth->authReady(), 5000);
            QVERIFY2(client->globalError().isEmpty(), qPrintable(client->globalError()));
            QVERIFY(!auth->authenticated());
            QVERIFY(!auth->guest());

            // Regression: startSession() replaces the callback gate, which used to lose
            // the image provider registered on the previous gate. Every fetched image
            // result was then silently dropped and QML Images stayed in Loading forever
            // ("images are not loading") even though the Rust fetch succeeded. The
            // session is ready here, so the fresh gate is active and a provider request
            // must complete end-to-end against a loopback-served poster.
            {
                QImage poster(64, 64, QImage::Format_RGBA8888);
                poster.fill(Qt::red);
                QBuffer pngBuffer;
                QVERIFY(pngBuffer.open(QIODevice::WriteOnly));
                QVERIFY(poster.save(&pngBuffer, "PNG"));
                const QByteArray pngBytes = pngBuffer.data();

                QTcpServer server;
                QVERIFY(server.listen(QHostAddress::LocalHost, 0));
                connect(&server, &QTcpServer::newConnection, &server, [&server, pngBytes]() {
                    auto* socket = server.nextPendingConnection();
                    if (socket == nullptr) {
                        return;
                    }
                    auto responded = std::make_shared<bool>(false);
                    const auto respond = [socket, pngBytes, responded]() {
                        if (*responded) {
                            return;
                        }
                        *responded = true;
                        socket->readAll();
                        const QByteArray response =
                            QByteArrayLiteral("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: ") +
                            QByteArray::number(pngBytes.size()) + QByteArrayLiteral("\r\nConnection: close\r\n\r\n") +
                            pngBytes;
                        socket->write(response);
                        socket->disconnectFromHost();
                    };
                    connect(socket, &QTcpSocket::readyRead, socket, respond);
                    // The request may already be buffered before the slot was connected,
                    // in which case readyRead will not fire again for it.
                    if (socket->bytesAvailable() > 0) {
                        respond();
                    }
                    connect(socket, &QTcpSocket::disconnected, socket, &QObject::deleteLater);
                });

                const QString posterUrl = QStringLiteral("http://127.0.0.1:%1/poster.png").arg(server.serverPort());
                const QString encoded = stremio::qt::encodeMediaImageUrl(posterUrl);
                QVERIFY(encoded.startsWith(QStringLiteral("image://stremio/")));
                const QString providerId = encoded.mid(QStringLiteral("image://stremio/").size());
                auto* response = imageProvider->requestImageResponse(providerId, QSize(64, 64));
                QVERIFY(response != nullptr);
                QSignalSpy finishedSpy(response, &QQuickImageResponse::finished);
                QTRY_VERIFY_WITH_TIMEOUT(finishedSpy.count() >= 1, 15000);
                QVERIFY2(response->errorString().isEmpty(), qPrintable(response->errorString()));
                QQuickTextureFactory* factory = response->textureFactory();
                QVERIFY(factory != nullptr);
                delete factory;
                delete response;
            }

            QQuickItem* contentItem = window->contentItem();
            QVERIFY(contentItem != nullptr);
            auto* splashPage = window->findChild<QQuickItem*>(QStringLiteral("startupSplashPage"));
            auto* authPage = window->findChild<QQuickItem*>(QStringLiteral("authPage"));
            auto* workspaceRow = window->findChild<QQuickItem*>(QStringLiteral("workspaceRow"));
            // The splash is Loader-managed: once startup completes
            // it is unloaded entirely rather than merely hidden.
            QVERIFY(splashPage == nullptr);
            QVERIFY(authPage != nullptr);
            QVERIFY(workspaceRow != nullptr);
            QVERIFY(authPage->isVisible());
            QCOMPARE(authPage->size(), QSizeF(1320, 800));
            QVERIFY(!workspaceRow->isVisible());

            // Guest login -> workspace shell -> details route & dropdowns -> sign out/in returns cleanly to AuthPage.
            auth->guestLogin();
            QTRY_VERIFY_WITH_TIMEOUT(auth->guest(), 5000);
            QVERIFY(workspaceRow->isVisible());
            QVERIFY(!authPage->isVisible());

            auto* details = engine.singletonInstance<stremio::qt::DetailsController*>(
                QStringLiteral("Stremio"), QStringLiteral("DetailsController"));
            QVERIFY(details != nullptr);
            stremio::qt::NavigationSnapshotState navState;
            navState.showDetails = true;
            navState.canGoBack = true;
            navState.detailsMediaId = QStringLiteral("tt01");
            emit client->navigationChanged(navState);

            stremio::qt::DetailsSyncState detailsState;
            detailsState.mediaId = QStringLiteral("tt01");
            detailsState.title = QStringLiteral("VisionQuest");
            detailsState.year = QStringLiteral("2026");
            detailsState.isSeries = false;
            emit client->detailsSynced(detailsState);

            stremio::qt::StreamEntry streamEntry;
            streamEntry.streamId = QStringLiteral("s1");
            streamEntry.name = QStringLiteral("1080p");
            streamEntry.provider = QStringLiteral("Torrentio");
            streamEntry.score = 77;
            emit client->streamsSynced({streamEntry}, {QStringLiteral("All"), QStringLiteral("Torrentio")});
            QTRY_VERIFY(details->hasContent());

            QList<QQuickItem*> mainCombos;
            for (QQuickItem* item : window->findChildren<QQuickItem*>()) {
                if (item->isVisible() &&
                    QString::fromLatin1(item->metaObject()->className()).contains(QStringLiteral("AppComboBox"))) {
                    mainCombos.append(item);
                }
            }
            QCOMPARE(mainCombos.size(), 2);
            window->show();
            QVERIFY(QTest::qWaitForWindowExposed(window));
            QTest::qWait(50);
            for (QQuickItem* combo : mainCombos) {
                QVERIFY(combo->width() > 0.0);
                QVERIFY(combo->height() > 0.0);
                auto* content = combo->property("contentItem").value<QQuickItem*>();
                QVERIFY(content != nullptr);
                QVERIFY(content->isVisible());
                auto* popup = combo->property("popup").value<QObject*>();
                QVERIFY(popup != nullptr);
                const QPointF center = combo->mapToScene(QPointF(combo->width() / 2.0, combo->height() / 2.0));
                QTest::mouseClick(window, Qt::LeftButton, Qt::NoModifier, center.toPoint());
                QTRY_VERIFY(popup->property("visible").toBool());
                QMetaObject::invokeMethod(popup, "close");
                QTRY_VERIFY(!popup->property("visible").toBool());
            }

            navState.showDetails = false;
            navState.canGoBack = false;
            navState.detailsMediaId.clear();
            emit client->navigationChanged(navState);

            auth->logout();
            QTRY_VERIFY_WITH_TIMEOUT(!auth->guest() && !auth->authenticated(), 5000);
            QVERIFY(authPage->isVisible());
            QVERIFY(!workspaceRow->isVisible());
            QVERIFY2(client->globalError().isEmpty(), qPrintable(client->globalError()));
            QCOMPARE(nav->activeTab(), 0);

            // Closing the window must NOT shut down AppSession prematurely before Main & render thread exit.
            QVERIFY(window->close());
            // Wait until the close has actually been processed (the
            // visibility flip), not a fixed sleep: a loaded machine can
            // leave a queued close unprocessed after a timed wait, or
            // process it instantly, making a sleep-based check race
            // either way.
            QTRY_VERIFY_WITH_TIMEOUT(!window->isVisible(), 5000);
            QCoreApplication::processEvents();
            QVERIFY(!client->sessionShutDown());
            QVERIFY(client->sessionReady());
        }

        if (imageProvider != nullptr) {
            imageProvider->detach();
        }
        client->shutdownSession();
        QVERIFY(client->sessionShutDown());
        QVERIFY(!client->sessionReady());
        QVERIFY2(client->sessionError().isEmpty(), qPrintable(client->sessionError()));

        const QDir appDataDir(isolatedRoot);
        const QFileInfo dbFile(appDataDir.filePath(QStringLiteral("stremio.db")));
        QVERIFY(dbFile.exists());
        QVERIFY(dbFile.size() > 0);

        const QFileInfo walFile(appDataDir.filePath(QStringLiteral("stremio.db-wal")));
        QVERIFY(!walFile.exists() || walFile.size() == 0);
    }

    void authControllerPreservesSessionExpiryAndHandlesGuestFlow() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::AuthController auth(&bridge);

        QVERIFY(!auth.authReady());
        auth.submitLogin(QStringLiteral("viewer@example.com"), QStringLiteral("secret"));
        QVERIFY(!auth.errorMessage().isEmpty());

        emit bridge.authErrorReceived(QStringLiteral("Session expired"));
        emit bridge.loggedOut();
        QVERIFY(auth.authReady());
        QVERIFY(!auth.authenticated());
        QCOMPARE(auth.errorMessage(), QStringLiteral("Session expired"));

        emit bridge.guestLoginActivated();
        QVERIFY(auth.guest());
        QVERIFY(!auth.authenticated());
        QVERIFY(auth.errorMessage().isEmpty());

        emit bridge.profileSwitchedCleanup();
        QVERIFY(!auth.guest());
        QVERIFY(!auth.authenticated());

        emit bridge.authUpdated(stremio::qt::AuthState {
            .authenticated = true,
            .guest = false,
            .email = QStringLiteral("viewer@example.com"),
            .avatarLetter = QStringLiteral("V"),
            .avatarUrl = QStringLiteral("https://example.com/avatar.png"),
        });
        QVERIFY(auth.authenticated());
        QCOMPARE(auth.email(), QStringLiteral("viewer@example.com"));
        QCOMPARE(auth.avatarLetter(), QStringLiteral("V"));
        QVERIFY(auth.avatarSource().startsWith(QStringLiteral("image://stremio/b64/")));
        QVERIFY(auth.errorMessage().isEmpty());
    }

    void modelsProjectSafeRoleNamesAndPreserveEpisodeState() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::BoardController board(&bridge);
        stremio::qt::DetailsController details(&bridge);
        stremio::qt::ThemeHelper helper;

        const QUrl mediaUrl = helper.mediaImageUrl(QStringLiteral("https://example.com/poster.jpg"));
        QVERIFY(mediaUrl.toString().startsWith(QStringLiteral("image://stremio/b64/")));

        const auto roles = board.continueWatchingModel()->roleNames().values();
        QVERIFY(roles.contains(QByteArray("mediaId")));
        QVERIFY(!roles.contains(QByteArray("id")));

        stremio::qt::MediaCardEntry card;
        card.mediaId = QStringLiteral("tt01");
        card.mediaType = QStringLiteral("movie");
        card.title = QStringLiteral("The Odyssey");
        card.posterUrl = QStringLiteral("https://example.com/odyssey.jpg");

        stremio::qt::BoardSectionEntry section;
        section.title = QStringLiteral("Popular - Movie");
        section.rType = QStringLiteral("movie");
        section.items.append(card);

        stremio::qt::BoardSyncState boardState;
        boardState.showServerWarning = true;
        boardState.continueWatching = {card};
        boardState.sections = {section};
        emit bridge.boardSynced(boardState);
        QVERIFY(board.showServerWarning());
        QCOMPARE(board.continueWatchingModel()->count(), 1);
        QCOMPARE(board.sectionsModel()->count(), 1);

        stremio::qt::EpisodeEntry ep;
        ep.episodeId = QStringLiteral("tt02:1:1");
        ep.title = QStringLiteral("Pilot");
        ep.season = 1;
        ep.episodeNum = 1;

        stremio::qt::DetailsSyncState fullDetails;
        fullDetails.mediaId = QStringLiteral("tt02");
        fullDetails.title = QStringLiteral("Series");
        fullDetails.isSeries = true;
        fullDetails.hasEpisodes = true;
        fullDetails.episodes = {ep};
        emit bridge.detailsSynced(fullDetails);
        QCOMPARE(details.episodesModel()->count(), 1);

        // Incremental flag sync with hasEpisodes == false must retain existing episodes.
        stremio::qt::DetailsSyncState incrementalDetails;
        incrementalDetails.mediaId = QStringLiteral("tt02");
        incrementalDetails.title = QStringLiteral("Series");
        incrementalDetails.isInLibrary = true;
        incrementalDetails.isSeries = true;
        incrementalDetails.hasEpisodes = false;
        emit bridge.detailsSynced(incrementalDetails);
        QCOMPARE(details.episodesModel()->count(), 1);
        QVERIFY(details.isInLibrary());

        // Stream provider filtering and ranking mode default.
        QCOMPARE(details.rankingMode(), QStringLiteral("Smart"));
        QCOMPARE(details.activeProvider(), QStringLiteral("All"));

        stremio::qt::StreamEntry s1;
        s1.streamId = QStringLiteral("s1");
        s1.name = QStringLiteral("1080p");
        s1.provider = QStringLiteral("Torrentio");
        s1.score = 20;

        stremio::qt::StreamEntry s2;
        s2.streamId = QStringLiteral("s2");
        s2.name = QStringLiteral("720p");
        s2.provider = QStringLiteral("MediaFusion");
        s2.score = 10;

        emit bridge.streamsSynced({s1, s2},
                                  {QStringLiteral("All"), QStringLiteral("Torrentio"), QStringLiteral("MediaFusion")});
        QCOMPARE(details.streamsModel()->count(), 2);

        details.setActiveProvider(QStringLiteral("Torrentio"));
        QCOMPARE(details.activeProvider(), QStringLiteral("Torrentio"));
        QCOMPARE(details.streamsModel()->count(), 1);
        QCOMPARE(details.streamsModel()
                     ->data(details.streamsModel()->index(0), stremio::qt::StreamListModel::StreamIdRole)
                     .toString(),
                 QStringLiteral("s1"));

        // Discover searchable catalog state syncs and resets on profile switch.
        stremio::qt::DiscoverController discover(&bridge);
        stremio::qt::DiscoverSyncState discoverState;
        discoverState.loading = true;
        discoverState.supportsSearch = true;
        discoverState.activeSearch = QStringLiteral("dune");
        discoverState.catalogs = {QStringLiteral("Popular"), QStringLiteral("Popular")};
        discoverState.activeCatalog = QStringLiteral("Popular");
        discoverState.activeCatalogIndex = 1;
        discoverState.posterShape = QStringLiteral("landscape");
        emit bridge.discoverSynced(discoverState);
        QVERIFY(discover.loading());
        QVERIFY(discover.supportsSearch());
        QCOMPARE(discover.activeSearch(), QStringLiteral("dune"));
        QCOMPARE(discover.activeCatalogIndex(), 1);
        QCOMPARE(discover.posterShape(), QStringLiteral("landscape"));

        emit bridge.profileSwitchedCleanup();
        QVERIFY(!discover.loading());
        QVERIFY(!discover.supportsSearch());
        QVERIFY(discover.activeSearch().isEmpty());
        QCOMPARE(discover.activeCatalogIndex(), -1);
        QCOMPARE(discover.posterShape(), QStringLiteral("poster"));
        QCOMPARE(details.activeProvider(), QStringLiteral("All"));
        QCOMPARE(details.streamsModel()->count(), 0);

        stremio::qt::StremioIconProvider iconProvider;
        QSize iconSize;
        const QImage rendered =
            iconProvider.requestImage(QStringLiteral("home?color=ff7b5bf5"), &iconSize, QSize(32, 32));
        QVERIFY(!rendered.isNull());
        QCOMPARE(rendered.size(), QSize(32, 32));
    }

    void contentSettingsControllerProjectsGroupsFiltersAndResets() {
        stremio::qt::BridgeClient bridge;
        bridge.setForcedDispatchResultForTest(true);
        stremio::qt::ContentSettingsController controller(&bridge);

        QVERIFY(!controller.canCustomize());
        QCOMPARE(controller.activeGroup(), QStringLiteral("Board"));
        QCOMPARE(controller.itemsModel()->count(), 0);

        const auto makeItem = [](const QString& key, const QString& group, int position, bool visible,
                                 const QString& customTitle, const QString& defaultTitle, const QString& addonName,
                                 const QString& catalogType, const QString& catalogId) {
            stremio::qt::ContentSettingsItemEntry item;
            item.key = key;
            item.group = group;
            item.position = position;
            item.visible = visible;
            item.customTitle = customTitle;
            item.defaultTitle = defaultTitle;
            item.effectiveTitle = customTitle.isEmpty() ? defaultTitle : customTitle;
            item.addonName = addonName;
            item.catalogType = catalogType;
            item.catalogId = catalogId;
            item.transportUrl = QStringLiteral("https://addon-a.example/manifest.json");
            return item;
        };

        stremio::qt::ContentSettingsSyncState state;
        state.canCustomize = true;
        state.authenticated = true;
        state.items = {
            makeItem(QStringLiteral("Board|https://addon-a.example/manifest.json|movie|top"), QStringLiteral("Board"),
                     0, true, QString(), QStringLiteral("Top Movies"), QStringLiteral("Addon A"),
                     QStringLiteral("movie"), QStringLiteral("top")),
            makeItem(QStringLiteral("Board|https://addon-a.example/manifest.json|series|shows"),
                     QStringLiteral("Board"), 1, true, QStringLiteral("My Shows"), QStringLiteral("Shows"),
                     QStringLiteral("Addon A"), QStringLiteral("series"), QStringLiteral("shows")),
            makeItem(QStringLiteral("Board|https://addon-a.example/manifest.json|movie|new"), QStringLiteral("Board"),
                     2, false, QString(), QStringLiteral("New Movies"), QStringLiteral("Addon A"),
                     QStringLiteral("movie"), QStringLiteral("new")),
            makeItem(QStringLiteral("Search|https://addon-a.example/manifest.json|movie|top"), QStringLiteral("Search"),
                     0, true, QString(), QStringLiteral("Top Movies"), QStringLiteral("Addon A"),
                     QStringLiteral("movie"), QStringLiteral("top")),
            makeItem(QStringLiteral("Streams|https://addon-a.example/manifest.json"), QStringLiteral("Streams"), 0,
                     true, QStringLiteral("Alpha"), QStringLiteral("Addon A"), QStringLiteral("Addon A"), QString(),
                     QString()),
        };
        state.boardTotal = 3;
        state.boardVisible = 2;
        state.searchTotal = 1;
        state.searchVisible = 1;
        state.streamsTotal = 1;
        state.streamsVisible = 1;
        state.targetProfileId = QStringLiteral("sub-1");
        state.targetProfileName = QStringLiteral("Kids");

        emit bridge.contentSettingsSynced(state);
        QVERIFY(controller.canCustomize());
        QVERIFY(controller.authenticated());
        QCOMPARE(controller.boardCount(), 3);
        QCOMPARE(controller.boardVisibleCount(), 2);
        QCOMPARE(controller.streamsCount(), 1);
        QCOMPARE(controller.targetProfileId(), QStringLiteral("sub-1"));
        QCOMPARE(controller.targetProfileName(), QStringLiteral("Kids"));
        controller.setTargetProfile(QStringLiteral("sub-1"));
        controller.clearTargetProfile();

        auto* model = controller.itemsModel();
        QCOMPARE(model->count(), 3);
        QCOMPARE(model->data(model->index(0), stremio::qt::ContentSettingsModel::KeyRole).toString(),
                 QStringLiteral("Board|https://addon-a.example/manifest.json|movie|top"));
        QVERIFY(!model->data(model->index(0), stremio::qt::ContentSettingsModel::CanMoveUpRole).toBool());
        QVERIFY(model->data(model->index(0), stremio::qt::ContentSettingsModel::CanMoveDownRole).toBool());
        QVERIFY(model->data(model->index(1), stremio::qt::ContentSettingsModel::HasCustomTitleRole).toBool());
        QVERIFY(!model->data(model->index(2), stremio::qt::ContentSettingsModel::VisibleRole).toBool());

        // Search filtering narrows rows and disables moves entirely.
        controller.setSearchQuery(QStringLiteral("shows"));
        QCOMPARE(model->count(), 1);
        QVERIFY(!model->data(model->index(0), stremio::qt::ContentSettingsModel::CanMoveUpRole).toBool());
        QVERIFY(!model->data(model->index(0), stremio::qt::ContentSettingsModel::CanMoveDownRole).toBool());
        controller.setSearchQuery(QString());
        QCOMPARE(model->count(), 3);

        controller.setActiveGroup(QStringLiteral("Streams"));
        QCOMPARE(model->count(), 1);
        QCOMPARE(model->data(model->index(0), stremio::qt::ContentSettingsModel::EffectiveTitleRole).toString(),
                 QStringLiteral("Alpha"));
        QVERIFY(model->data(model->index(0), stremio::qt::ContentSettingsModel::CatalogIdRole).toString().isEmpty());
        controller.setActiveGroup(QStringLiteral("Board"));

        // A rename updates the row in place: dataChanged, never a reset.
        QSignalSpy changedSpy(model, &QAbstractListModel::dataChanged);
        QSignalSpy resetSpy(model, &QAbstractListModel::modelAboutToBeReset);
        stremio::qt::ContentSettingsSyncState renamed = state;
        renamed.items[0].customTitle = QStringLiteral("Renamed");
        renamed.items[0].effectiveTitle = QStringLiteral("Renamed");
        emit bridge.contentSettingsSynced(renamed);
        QVERIFY(changedSpy.count() >= 1);
        QCOMPARE(resetSpy.count(), 0);
        QCOMPARE(model->data(model->index(0), stremio::qt::ContentSettingsModel::EffectiveTitleRole).toString(),
                 QStringLiteral("Renamed"));

        // A reorder emits rowsMoved, not a reset, and roles track new rows.
        QSignalSpy movedSpy(model, &QAbstractListModel::rowsMoved);
        stremio::qt::ContentSettingsSyncState reordered = renamed;
        reordered.items = {renamed.items.at(1), renamed.items.at(0), renamed.items.at(2), renamed.items.at(3),
                           renamed.items.at(4)};
        reordered.items[0].position = 0;
        reordered.items[1].position = 1;
        emit bridge.contentSettingsSynced(reordered);
        QVERIFY(movedSpy.count() >= 1);
        QCOMPARE(resetSpy.count(), 0);
        QCOMPARE(model->data(model->index(0), stremio::qt::ContentSettingsModel::KeyRole).toString(),
                 QStringLiteral("Board|https://addon-a.example/manifest.json|series|shows"));
        QVERIFY(!model->data(model->index(2), stremio::qt::ContentSettingsModel::CanMoveDownRole).toBool());

        // Growing the list notifies the previous last row, whose
        // canMoveDown role flips, and an identical re-emit stays silent.
        const int changesBeforeGrowth = changedSpy.count();
        stremio::qt::ContentSettingsSyncState grown = reordered;
        grown.items.insert(3, makeItem(QStringLiteral("Board|https://addon-a.example/manifest.json|movie|extra"),
                                       QStringLiteral("Board"), 3, true, QString(), QStringLiteral("Extra Movies"),
                                       QStringLiteral("Addon A"), QStringLiteral("movie"), QStringLiteral("extra")));
        grown.boardTotal = 4;
        grown.boardVisible = 3;
        emit bridge.contentSettingsSynced(grown);
        QCOMPARE(model->count(), 4);
        bool previousLastNotified = false;
        for (int i = changesBeforeGrowth; i < changedSpy.count(); ++i) {
            const QModelIndex changedIndex = changedSpy.at(i).at(0).value<QModelIndex>();
            if (changedIndex.row() == 2) {
                previousLastNotified = true;
            }
        }
        QVERIFY(previousLastNotified);
        QVERIFY(model->data(model->index(2), stremio::qt::ContentSettingsModel::CanMoveDownRole).toBool());
        const int changesAfterGrowth = changedSpy.count();
        emit bridge.contentSettingsSynced(grown);
        QCOMPARE(changedSpy.count(), changesAfterGrowth);

        // A multi-row structural change notifies every row: two
        // insertions at the front flip canMoveUp for the previous first
        // row (now at index 2), which edge-only dirty tracking misses.
        const int changesBeforeFrontGrowth = changedSpy.count();
        stremio::qt::ContentSettingsSyncState frontGrown = grown;
        frontGrown.items.insert(
            0, makeItem(QStringLiteral("Board|https://addon-a.example/manifest.json|movie|front-one"),
                        QStringLiteral("Board"), 0, true, QString(), QStringLiteral("Front One"),
                        QStringLiteral("Addon A"), QStringLiteral("movie"), QStringLiteral("front-one")));
        frontGrown.items.insert(
            1, makeItem(QStringLiteral("Board|https://addon-a.example/manifest.json|movie|front-two"),
                        QStringLiteral("Board"), 1, true, QString(), QStringLiteral("Front Two"),
                        QStringLiteral("Addon A"), QStringLiteral("movie"), QStringLiteral("front-two")));
        frontGrown.boardTotal = 6;
        frontGrown.boardVisible = 5;
        emit bridge.contentSettingsSynced(frontGrown);
        QCOMPARE(model->count(), 6);
        QList<int> notifiedRows;
        for (int i = changesBeforeFrontGrowth; i < changedSpy.count(); ++i) {
            notifiedRows.append(changedSpy.at(i).at(0).value<QModelIndex>().row());
        }
        for (int row = 0; row < model->count(); ++row) {
            QVERIFY2(notifiedRows.contains(row), "structural change must dirty every row");
        }
        QVERIFY(model->data(model->index(2), stremio::qt::ContentSettingsModel::CanMoveUpRole).toBool());

        // Mutation invokables dispatch through the bridge (forced in tests).
        const QString firstKey = model->data(model->index(0), stremio::qt::ContentSettingsModel::KeyRole).toString();
        controller.moveItemDown(firstKey);
        controller.moveItemUp(firstKey);
        controller.moveItemTo(firstKey, 99);
        controller.setItemVisible(firstKey, false);
        controller.setItemTitle(firstKey, QStringLiteral("Mine"));
        controller.resetItemTitle(firstKey);
        controller.retrySync();

        // Sync errors surface and dismiss locally.
        emit bridge.contentSettingsSyncError(QStringLiteral("Could not sync catalog customization."));
        QCOMPARE(controller.syncError(), QStringLiteral("Could not sync catalog customization."));
        controller.dismissSyncError();
        QVERIFY(controller.syncError().isEmpty());

        // Opening on a group and a profile switch underneath resets cleanly.
        controller.openForGroup(QStringLiteral("Search"));
        QVERIFY(controller.dialogOpen());
        QCOMPARE(controller.activeGroup(), QStringLiteral("Search"));
        controller.setSearchQuery(QStringLiteral("abc"));
        emit bridge.contentSettingsSyncError(QStringLiteral("boom"));
        emit bridge.profileSwitchedCleanup();
        QVERIFY(!controller.dialogOpen());
        QVERIFY(controller.searchQuery().isEmpty());
        QVERIFY(controller.syncError().isEmpty());
        QVERIFY(!controller.canCustomize());
        QCOMPARE(controller.boardCount(), 0);
        QVERIFY(controller.targetProfileId().isEmpty());
        QCOMPARE(model->count(), 0);
    }

    void boardControllerTracksHiddenCatalogsAndUpdatesSectionsInPlace() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::BoardController board(&bridge);
        QVERIFY(!board.hasHiddenCatalogs());

        stremio::qt::ContentSettingsSyncState contentSettings;
        contentSettings.boardTotal = 3;
        contentSettings.boardVisible = 2;
        emit bridge.contentSettingsSynced(contentSettings);
        QVERIFY(board.hasHiddenCatalogs());

        emit bridge.profileSwitchedCleanup();
        QVERIFY(!board.hasHiddenCatalogs());

        stremio::qt::MediaCardEntry card;
        card.mediaId = QStringLiteral("tt01");
        card.mediaType = QStringLiteral("movie");
        card.title = QStringLiteral("The Odyssey");

        stremio::qt::BoardSectionEntry section;
        section.title = QStringLiteral("Old – Movie");
        section.rType = QStringLiteral("movie");
        section.catalogId = QStringLiteral("top");
        section.catalogIndex = 0;
        section.items.append(card);

        stremio::qt::BoardSyncState boardState;
        boardState.sections = {section};
        emit bridge.boardSynced(boardState);
        QCOMPARE(board.sectionsModel()->count(), 1);

        QSignalSpy changedSpy(board.sectionsModel(), &QAbstractListModel::dataChanged);
        QSignalSpy countSpy(board.sectionsModel(), &stremio::qt::BoardSectionModel::countChanged);
        QSignalSpy resetSpy(board.sectionsModel(), &QAbstractListModel::modelAboutToBeReset);

        section.title = QStringLiteral("Mine – Movie");
        section.catalogIndex = 4;
        boardState.sections = {section};
        emit bridge.boardSynced(boardState);

        QVERIFY(changedSpy.count() >= 1);
        QCOMPARE(countSpy.count(), 0);
        QCOMPARE(resetSpy.count(), 0);
        QCOMPARE(board.sectionsModel()
                     ->data(board.sectionsModel()->index(0), stremio::qt::BoardSectionModel::TitleRole)
                     .toString(),
                 QStringLiteral("Mine – Movie"));
        QCOMPARE(board.sectionsModel()
                     ->data(board.sectionsModel()->index(0), stremio::qt::BoardSectionModel::CatalogIndexRole)
                     .toInt(),
                 4);

        // An identical re-emit leaves the row untouched.
        const int changesBefore = changedSpy.count();
        emit bridge.boardSynced(boardState);
        QCOMPARE(changedSpy.count(), changesBefore);
    }

    void customizationDialogOpensListsItemsAndClosesCleanly() {
        QQmlEngine engine;
        auto* imageProvider = stremio::qt::registerStremioImageProviders(engine);
        auto* bridge = engine.singletonInstance<stremio::qt::BridgeClient*>(QStringLiteral("Stremio"),
                                                                            QStringLiteral("BridgeClient"));
        auto* controller = engine.singletonInstance<stremio::qt::ContentSettingsController*>(
            QStringLiteral("Stremio"), QStringLiteral("ContentSettingsController"));
        QVERIFY(bridge != nullptr);
        QVERIFY(controller != nullptr);
        bridge->setForcedDispatchResultForTest(true);

        stremio::qt::ContentSettingsSyncState state;
        state.canCustomize = true;
        state.authenticated = true;
        stremio::qt::ContentSettingsItemEntry first;
        first.key = QStringLiteral("Board|https://addon-a.example/manifest.json|movie|top");
        first.group = QStringLiteral("Board");
        first.position = 0;
        first.visible = true;
        first.defaultTitle = QStringLiteral("Top Movies");
        first.effectiveTitle = QStringLiteral("Top Movies");
        first.addonName = QStringLiteral("Addon A");
        first.catalogType = QStringLiteral("movie");
        first.catalogId = QStringLiteral("top");
        stremio::qt::ContentSettingsItemEntry second = first;
        second.key = QStringLiteral("Board|https://addon-a.example/manifest.json|series|shows");
        second.position = 1;
        second.catalogType = QStringLiteral("series");
        second.catalogId = QStringLiteral("shows");
        second.defaultTitle = QStringLiteral("Shows");
        second.effectiveTitle = QStringLiteral("Shows");
        state.items = {first, second};
        state.boardTotal = 2;
        state.boardVisible = 2;
        state.targetProfileId = QStringLiteral("sub-1");
        state.targetProfileName = QStringLiteral("Kids");
        emit bridge->contentSettingsSynced(state);
        QVERIFY(controller->canCustomize());

        // A query restored in the controller before the pane is created
        // must seed the pane's search field, matching the filtered list.
        controller->setSearchQuery(QStringLiteral("shows"));

        QQuickWindow window;
        window.resize(1280, 800);
        QQmlComponent component(&engine, QUrl(QStringLiteral("qrc:/qt/qml/Stremio/CatalogCustomizationDialog.qml")));
        QVERIFY2(component.isReady(), qPrintable(component.errorString()));
        const QScopedPointer<QObject> dialogObj(component.create());
        auto* dialog = dialogObj.data();
        QVERIFY(dialog != nullptr);
        dialog->setProperty("parent", QVariant::fromValue<QQuickItem*>(window.contentItem()));
        window.show();
        QVERIFY(QTest::qWaitForWindowExposed(&window));
        QVERIFY(!dialog->property("opened").toBool());

        controller->openForGroup(QStringLiteral("Board"));
        QVERIFY(controller->dialogOpen());
        QCOMPARE(controller->targetProfileName(), QStringLiteral("Kids"));
        QTRY_VERIFY(dialog->property("opened").toBool());

        // The pane lists the one Board row matching the restored query
        // through the incremental model, and its search field shows it.
        bool listsOneItem = false;
        bool searchFieldShowsQuery = false;
        for (QObject* child : dialog->findChildren<QObject*>()) {
            if (QString::fromLatin1(child->metaObject()->className()).contains(QStringLiteral("ListView")) &&
                child->property("count").toInt() == 1) {
                listsOneItem = true;
            }
            if (child->property("placeholderText").toString() == QStringLiteral("Search catalogs") &&
                child->property("text").toString() == QStringLiteral("shows")) {
                searchFieldShowsQuery = true;
            }
        }
        QVERIFY(listsOneItem);
        QVERIFY(searchFieldShowsQuery);

        controller->close();
        QVERIFY(!controller->dialogOpen());
        QTRY_VERIFY(!dialog->property("opened").toBool());

        // Signing out underneath an open dialog resets the controller
        // (guest mode cannot customize) and closes the dialog.
        controller->openForGroup(QStringLiteral("Board"));
        QTRY_VERIFY(dialog->property("opened").toBool());
        emit bridge->loggedOut();
        QVERIFY(!controller->dialogOpen());
        QVERIFY(!controller->canCustomize());
        QCOMPARE(controller->boardCount(), 0);
        QTRY_VERIFY(!dialog->property("opened").toBool());

        if (imageProvider != nullptr) {
            imageProvider->detach();
        }
    }

    void detailsPageDisplaysContentAndDropdownsOpenCleanly() {
        QQmlEngine engine;
        auto* imageProvider = stremio::qt::registerStremioImageProviders(engine);
        auto* bridge = engine.singletonInstance<stremio::qt::BridgeClient*>(QStringLiteral("Stremio"),
                                                                            QStringLiteral("BridgeClient"));
        auto* details = engine.singletonInstance<stremio::qt::DetailsController*>(QStringLiteral("Stremio"),
                                                                                  QStringLiteral("DetailsController"));
        QVERIFY(bridge != nullptr);
        QVERIFY(details != nullptr);

        QQuickWindow window;
        window.resize(1280, 800);

        QQmlComponent component(&engine, QUrl(QStringLiteral("qrc:/qt/qml/Stremio/DetailsPage.qml")));
        QVERIFY2(component.isReady(), qPrintable(component.errorString()));
        const QScopedPointer<QObject> pageObj(component.create());
        auto* page = qobject_cast<QQuickItem*>(pageObj.data());
        QVERIFY(page != nullptr);
        page->setParentItem(window.contentItem());
        page->setSize(QSizeF(1280, 800));
        window.show();
        QVERIFY(QTest::qWaitForWindowExposed(&window));

        // Loading state clears stale content until the next DetailsSynced arrives.
        stremio::qt::DetailsSyncState stale;
        stale.mediaId = QStringLiteral("tt00");
        stale.title = QStringLiteral("Stale");
        emit bridge->detailsSynced(stale);
        QVERIFY(details->hasContent());

        emit bridge->detailsLoadingChanged(true);
        QVERIFY(details->loading());
        QVERIFY(!details->hasContent());

        stremio::qt::DetailsSyncState state;
        state.mediaId = QStringLiteral("tt01");
        state.title = QStringLiteral("VisionQuest");
        state.description = QStringLiteral("A series description.");
        state.year = QStringLiteral("2026");
        state.posterUrl = QStringLiteral("https://example.com/poster.jpg");
        state.backgroundUrl = QStringLiteral("https://example.com/bg.jpg");
        state.isSeries = true;
        state.seasons = {1};
        state.activeSeason = 1;
        emit bridge->detailsLoadingChanged(false);
        emit bridge->detailsSynced(state);

        stremio::qt::StreamEntry s1;
        s1.streamId = QStringLiteral("s1");
        s1.name = QStringLiteral("1080p");
        s1.provider = QStringLiteral("Torrentio");
        s1.score = 77;
        emit bridge->streamsSynced({s1}, {QStringLiteral("All"), QStringLiteral("Torrentio")});

        QTRY_VERIFY(details->hasContent());
        QVERIFY(!details->posterSource().isEmpty());
        QVERIFY(!details->backgroundSource().isEmpty());

        page->setProperty("showEpisodesTab", false);
        QTest::qWait(50);

        QList<QQuickItem*> combos;
        for (QQuickItem* item : page->findChildren<QQuickItem*>()) {
            if (item->isVisible() &&
                QString::fromLatin1(item->metaObject()->className()).contains(QStringLiteral("AppComboBox"))) {
                combos.append(item);
            }
        }
        QCOMPARE(combos.size(), 2);
        for (QQuickItem* combo : combos) {
            QVERIFY(combo->width() > 0.0);
            QVERIFY(combo->height() > 0.0);
            auto* content = combo->property("contentItem").value<QQuickItem*>();
            QVERIFY(content != nullptr);
            QVERIFY(content->isVisible());
            QVERIFY(content->width() > 0.0);
            auto* popup = combo->property("popup").value<QObject*>();
            QVERIFY(popup != nullptr);
            const QPointF center = combo->mapToScene(QPointF(combo->width() / 2.0, combo->height() / 2.0));
            QTest::mouseClick(&window, Qt::LeftButton, Qt::NoModifier, center.toPoint());
            QTRY_VERIFY(popup->property("visible").toBool());
            QVERIFY(!window.grabWindow().isNull());
            QMetaObject::invokeMethod(popup, "close");
            QTRY_VERIFY(!popup->property("visible").toBool());
        }

        if (imageProvider != nullptr) {
            imageProvider->detach();
        }
    }

    void detailsControllerClearsLoadingAndIgnoresPreviewInFullDetails() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::DetailsController details(&bridge);

        stremio::qt::NavigationSnapshotState nav;
        nav.showDetails = true;
        nav.detailsMediaId = QStringLiteral("tt01");
        emit bridge.navigationChanged(nav);

        emit bridge.detailsLoadingChanged(true);
        QVERIFY(details.loading());
        QVERIFY(!details.hasContent());

        // Preview syncs must not overwrite or clear loading on the full details route.
        stremio::qt::DetailsSyncState previewState;
        previewState.mediaId = QStringLiteral("tt01");
        previewState.isPreview = true;
        previewState.title = QStringLiteral("Preview Title");
        emit bridge.detailsSynced(previewState);
        QVERIFY(details.loading());
        QVERIFY(!details.hasContent());

        // Stale syncs for a different mediaId must be ignored on the full details route.
        stremio::qt::DetailsSyncState staleState;
        staleState.mediaId = QStringLiteral("tt99");
        staleState.isPreview = false;
        staleState.title = QStringLiteral("Other Title");
        emit bridge.detailsSynced(staleState);
        QVERIFY(details.loading());
        QVERIFY(!details.hasContent());

        // Matching full details sync clears loading even if DetailsLoading(false) was missed.
        stremio::qt::DetailsSyncState fullState;
        fullState.mediaId = QStringLiteral("tt01");
        fullState.isPreview = false;
        fullState.title = QStringLiteral("VisionQuest");
        emit bridge.detailsSynced(fullState);
        QVERIFY(!details.loading());
        QVERIFY(details.hasContent());
        QCOMPARE(details.title(), QStringLiteral("VisionQuest"));
    }

    void detailsUserRatingProjectsAndIgnoresStaleUpdates() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::DetailsController details(&bridge);
        QSignalSpy streamsSpy(&details, &stremio::qt::DetailsController::streamsChanged);

        stremio::qt::DetailsSyncState fullState;
        fullState.mediaId = QStringLiteral("tt01");
        fullState.userRating = stremio::qt::DetailsUserRatingState {
            .mediaId = QStringLiteral("tt01"),
            .supported = true,
            .loading = false,
            .status = QStringLiteral("liked"),
            .error = {},
        };
        emit bridge.detailsSynced(fullState);
        QVERIFY(details.userRatingSupported());
        QCOMPARE(details.userRating(), QStringLiteral("liked"));
        QVERIFY(!details.userRatingLoading());
        QVERIFY(details.userRatingError().isEmpty());

        // Loading patch applies without disturbing streams.
        emit bridge.detailsUserRatingUpdated(stremio::qt::DetailsUserRatingState {
            .mediaId = QStringLiteral("tt01"),
            .supported = true,
            .loading = true,
            .status = QStringLiteral("liked"),
            .error = {},
        });
        QVERIFY(details.userRatingLoading());
        QCOMPARE(details.userRating(), QStringLiteral("liked"));

        // A patch for another title is stale and must be ignored.
        emit bridge.detailsUserRatingUpdated(stremio::qt::DetailsUserRatingState {
            .mediaId = QStringLiteral("tt99"),
            .supported = true,
            .loading = false,
            .status = QStringLiteral("loved"),
            .error = {},
        });
        QCOMPARE(details.userRating(), QStringLiteral("liked"));
        QVERIFY(details.userRatingLoading());

        // Error state stays supported so the user can retry.
        emit bridge.detailsUserRatingUpdated(stremio::qt::DetailsUserRatingState {
            .mediaId = QStringLiteral("tt01"),
            .supported = true,
            .loading = false,
            .status = QStringLiteral(""),
            .error = QStringLiteral("Your rating couldn't be updated. Please try again."),
        });
        QVERIFY(details.userRatingSupported());
        QVERIFY(!details.userRatingLoading());
        QCOMPARE(details.userRatingError(), QStringLiteral("Your rating couldn't be updated. Please try again."));
        QCOMPARE(streamsSpy.count(), 0);

        // Profile cleanup resets rating state.
        emit bridge.profileSwitchedCleanup();
        QVERIFY(!details.userRatingSupported());
        QCOMPARE(details.userRating(), QStringLiteral(""));
        QVERIFY(details.userRatingError().isEmpty());

        // Logout also resets it.
        emit bridge.detailsSynced(fullState);
        QVERIFY(details.userRatingSupported());
        emit bridge.loggedOut();
        QVERIFY(!details.userRatingSupported());
        QCOMPARE(details.userRating(), QStringLiteral(""));
    }

    void controllersDiscardStaleStateAndKeepSubmittedSearchStable() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::AddonsController addons(&bridge);
        stremio::qt::CalendarController calendar(&bridge);
        stremio::qt::DetailsController details(&bridge);
        stremio::qt::ProfilePickerController profiles(&bridge);
        stremio::qt::SearchController search(&bridge);

        addons.setSource(QStringLiteral("Community"));
        QSignalSpy filtersSpy(&addons, &stremio::qt::AddonsController::filtersChanged);
        emit bridge.profileSwitchedCleanup();
        QCOMPARE(addons.activeSource(), QStringLiteral("Installed"));
        QCOMPARE(filtersSpy.count(), 1);

        emit bridge.communityAddonsLoading();
        QVERIFY(addons.communityLoading());
        stremio::qt::AddonItemEntry staleAddon;
        staleAddon.name = QStringLiteral("Stale");
        emit bridge.communityAddonsLoaded({staleAddon}, true, false, std::numeric_limits<std::uint64_t>::max());
        emit bridge.communityAddonsUnavailable(QStringLiteral("Stale failure"),
                                               std::numeric_limits<std::uint64_t>::max());
        QVERIFY(addons.communityLoading());
        QCOMPARE(addons.itemsModel()->count(), 0);

        stremio::qt::CalendarCellEntry cell;
        cell.blank = false;
        cell.day = 4;
        stremio::qt::CalendarMediaItemEntry calendarItem;
        calendarItem.metaId = QStringLiteral("tt01");
        cell.items = {calendarItem};
        stremio::qt::CalendarSyncState calendarState;
        calendarState.selectedYear = 2026;
        calendarState.selectedMonth = QStringLiteral("December");
        calendarState.previousMonth = QStringLiteral("November");
        calendarState.nextMonth = QStringLiteral("January");
        calendarState.rowCount = 1;
        calendarState.cells = {cell};
        emit bridge.calendarSynced(calendarState);
        QCOMPARE(calendar.selectedMonth(), QStringLiteral("December"));
        QCOMPARE(calendar.selectedDayItemsModel()->count(), 1);
        emit bridge.profileSwitchedCleanup();
        QVERIFY(calendar.selectedMonth().isEmpty());
        QCOMPARE(calendar.cellsModel()->count(), 0);
        QCOMPARE(calendar.selectedDayItemsModel()->count(), 0);
        emit bridge.calendarSynced(calendarState);
        QCOMPARE(calendar.selectedMonth(), QStringLiteral("December"));

        stremio::qt::StreamEntry stream;
        stream.streamId = QStringLiteral("s1");
        stream.provider = QStringLiteral("Torrentio");
        emit bridge.streamsSynced({stream}, {QStringLiteral("All"), QStringLiteral("Torrentio")});
        details.setActiveProvider(QStringLiteral("Torrentio"));
        emit bridge.rankingSettingsUpdated(QStringLiteral("Quality"), true);
        emit bridge.detailsLoadingChanged(true);
        QCOMPARE(details.streamsModel()->count(), 0);
        QVERIFY(details.providers().isEmpty());
        QCOMPARE(details.activeProvider(), QStringLiteral("All"));
        emit bridge.profileSwitchedCleanup();
        QCOMPARE(details.rankingMode(), QStringLiteral("Quality"));
        QVERIFY(details.showFilteredStreams());

        emit bridge.profileManagerMessageReceived(QStringLiteral("Could not switch profile: PIN is incorrect"));
        QCOMPARE(profiles.managerMessage(), QStringLiteral("Could not switch profile: PIN is incorrect"));
        QVERIFY(!profiles.managerIsSuccess());
        QVERIFY(!profiles.managerIsWarning());

        stremio::qt::SearchSuggestionEntry suggestion;
        suggestion.title = QStringLiteral("Existing suggestion");
        emit bridge.searchLocalSynced({suggestion});
        emit bridge.searchSubmitted(QStringLiteral("submitted query"));
        search.editQuery(QStringLiteral("draft query"));
        QCOMPARE(search.query(), QStringLiteral("draft query"));
        QCOMPARE(search.submittedQuery(), QStringLiteral("submitted query"));
    }

    void libraryControllerUpdatesStateAndContinueWatchingMode() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::LibraryController library(&bridge);

        QCOMPARE(library.types(), QStringList({QStringLiteral("All"), QStringLiteral("Movies"),
                                               QStringLiteral("Series"), QStringLiteral("Others")}));
        QCOMPARE(library.sortOptions().size(), 6);
        QCOMPARE(library.activeType(), QStringLiteral("All"));
        QCOMPARE(library.activeSort(), QStringLiteral("Last Watched"));
        QVERIFY(!library.continueWatchingMode());
        QCOMPARE(library.itemsModel()->count(), 0);

        stremio::qt::LibrarySyncState state;
        state.hasNextPage = true;
        state.authenticated = true;
        state.hasActiveType = true;
        state.activeType = QStringLiteral("Series");
        state.activeSort = QStringLiteral("Most Watched");
        state.items = {stremio::qt::MediaCardEntry {
            .mediaId = QStringLiteral("tt0903747"),
            .mediaType = QStringLiteral("series"),
            .videoId = QStringLiteral("tt0903747:1:1"),
            .title = QStringLiteral("Breaking Bad"),
            .posterUrl = QString(),
            .description = QStringLiteral("series"),
            .showCheckmark = false,
            .showProgress = true,
            .progressValue = 0.45F,
            .newVideos = 3,
            .canPlay = true,
        }};
        emit bridge.librarySynced(state);

        QVERIFY(library.hasNextPage());
        QVERIFY(library.authenticated());
        QCOMPARE(library.activeType(), QStringLiteral("Series"));
        QCOMPARE(library.activeSort(), QStringLiteral("Most Watched"));
        QCOMPARE(library.itemsModel()->count(), 1);

        QSignalSpy libraryChangedSpy(&library, &stremio::qt::LibraryController::libraryChanged);
        emit bridge.libraryMetaUpdated(true, true);
        QCOMPARE(libraryChangedSpy.count(), 1);

        emit bridge.libraryMetaUpdated(false, true);
        QVERIFY(!library.hasNextPage());
        QVERIFY(library.authenticated());

        emit bridge.libraryContinueWatchingModeChanged(true);
        QVERIFY(library.continueWatchingMode());

        QSignalSpy resetSpy(&library, &stremio::qt::LibraryController::resetScrollRequested);
        emit bridge.libraryResetScroll();
        QCOMPARE(resetSpy.count(), 1);

        emit bridge.profileSwitchedCleanup();
        QCOMPARE(library.itemsModel()->count(), 0);
        QVERIFY(!library.continueWatchingMode());
        QCOMPARE(library.activeType(), QStringLiteral("All"));
        QCOMPARE(library.activeSort(), QStringLiteral("Last Watched"));
    }

    void calendarControllerTracksMonthGridAndSelectedDay() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::CalendarController calendar(&bridge);

        QVERIFY(!calendar.loading());
        QCOMPARE(calendar.cellsModel()->count(), 0);
        QCOMPARE(calendar.selectedDayItemsModel()->count(), 0);

        emit bridge.calendarLoadingChanged(true);
        QVERIFY(calendar.loading());

        stremio::qt::CalendarSyncState state;
        state.selectedYear = 2026;
        state.selectedMonth = QStringLiteral("December");
        state.previousMonth = QStringLiteral("November");
        state.nextMonth = QStringLiteral("January");
        state.rowCount = 1;
        state.cells = {
            stremio::qt::CalendarCellEntry {
                .blank = true,
                .day = 0,
                .today = false,
                .items = {},
            },
            stremio::qt::CalendarCellEntry {
                .blank = false,
                .day = 7,
                .today = true,
                .items =
                    {
                        stremio::qt::CalendarMediaItemEntry {
                            .metaId = QStringLiteral("tt0944947"),
                            .mediaType = QStringLiteral("series"),
                            .videoId = QStringLiteral("tt0944947:1:1"),
                            .title = QStringLiteral("Game of Thrones"),
                            .posterUrl = QStringLiteral("https://example.com/got.jpg"),
                        },
                    },
            },
            stremio::qt::CalendarCellEntry {
                .blank = false,
                .day = 8,
                .today = false,
                .items = {},
            },
        };

        emit bridge.calendarSynced(state);
        QVERIFY(!calendar.loading());
        QCOMPARE(calendar.selectedYear(), 2026);
        QCOMPARE(calendar.selectedMonth(), QStringLiteral("December"));
        QCOMPARE(calendar.previousMonth(), QStringLiteral("November"));
        QCOMPARE(calendar.nextMonth(), QStringLiteral("January"));
        QCOMPARE(calendar.rowCount(), 1);
        QCOMPARE(calendar.cellsModel()->count(), 3);
        // Auto-selects today (day 7)
        QCOMPARE(calendar.selectedDay(), 7);
        QVERIFY(calendar.selectedDayIsToday());
        QCOMPARE(calendar.selectedDayItemsModel()->count(), 1);
        QCOMPARE(calendar.selectedDayItemsModel()
                     ->data(calendar.selectedDayItemsModel()->index(0), stremio::qt::CalendarItemListModel::TitleRole)
                     .toString(),
                 QStringLiteral("Game of Thrones"));

        // Selecting day 8 updates selectedDay and clears selectedDayItemsModel
        calendar.selectDay(8);
        QCOMPARE(calendar.selectedDay(), 8);
        QVERIFY(!calendar.selectedDayIsToday());
        QCOMPARE(calendar.selectedDayItemsModel()->count(), 0);
        QVERIFY(calendar.cellsModel()
                    ->data(calendar.cellsModel()->index(2), stremio::qt::CalendarCellListModel::SelectedRole)
                    .toBool());

        // Blank day selection is ignored
        calendar.selectDay(0);
        QCOMPARE(calendar.selectedDay(), 8);

        emit bridge.profileSwitchedCleanup();
        QCOMPARE(calendar.cellsModel()->count(), 0);
        QCOMPARE(calendar.selectedDayItemsModel()->count(), 0);
        QCOMPARE(calendar.selectedDay(), 0);
        QCOMPARE(calendar.selectedYear(), 0);
    }

    void addonsControllerFiltersAndTracksDetailsState() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::AddonsController addons(&bridge);

        QCOMPARE(addons.activeSource(), QStringLiteral("Installed"));
        QCOMPARE(addons.activeType(), QStringLiteral("All"));
        QVERIFY(addons.canMutateAddons());
        QCOMPARE(addons.itemsModel()->count(), 0);

        // A restricted sub-profile locks add-on mutations.
        emit bridge.addonPermissionsUpdated(true, false);
        QVERIFY(addons.addonsLocked());
        QVERIFY(!addons.canManageAddons());
        QVERIFY(!addons.canMutateAddons());

        emit bridge.addonPermissionsUpdated(false, true);
        QVERIFY(addons.canMutateAddons());

        stremio::qt::AddonItemEntry cinemeta;
        cinemeta.id = QStringLiteral("com.stremio.cinemeta");
        cinemeta.name = QStringLiteral("Cinemeta");
        cinemeta.version = QStringLiteral("v.3.0.14");
        cinemeta.isInstalled = true;
        cinemeta.transportUrl = QStringLiteral("https://v3-cinemeta.strem.io/manifest.json");
        cinemeta.typesLabel = QStringLiteral("Movie & Series");
        cinemeta.supportsMovie = true;
        cinemeta.supportsSeries = true;
        cinemeta.official = true;
        cinemeta.protectedAddon = true;

        stremio::qt::AddonItemEntry openSubtitles;
        openSubtitles.id = QStringLiteral("org.stremio.opensubtitles");
        openSubtitles.name = QStringLiteral("OpenSubtitles");
        openSubtitles.version = QStringLiteral("v.1.0.0");
        openSubtitles.isInstalled = false;
        openSubtitles.transportUrl = QStringLiteral("https://opensubtitles.strem.io/manifest.json");
        openSubtitles.typesLabel = QStringLiteral("Subtitles");
        openSubtitles.configurable = true;
        openSubtitles.official = true;

        stremio::qt::AddonsSyncState syncState;
        syncState.hasNextPage = true;
        syncState.items = {cinemeta, openSubtitles};
        emit bridge.addonsSynced(syncState);

        QCOMPARE(addons.itemsModel()->count(), 1);
        QCOMPARE(
            addons.itemsModel()->data(addons.itemsModel()->index(0), stremio::qt::AddonListModel::NameRole).toString(),
            QStringLiteral("Cinemeta"));
        QVERIFY(addons.itemsModel()
                    ->data(addons.itemsModel()->index(0), stremio::qt::AddonListModel::ProtectedAddonRole)
                    .toBool());

        addons.setSource(QStringLiteral("Official"));
        QVERIFY(addons.hasNextPage());
        QCOMPARE(addons.itemsModel()->count(), 2);

        addons.setType(QStringLiteral("Other"));
        QCOMPARE(addons.itemsModel()->count(), 1);
        QCOMPARE(
            addons.itemsModel()->data(addons.itemsModel()->index(0), stremio::qt::AddonListModel::NameRole).toString(),
            QStringLiteral("OpenSubtitles"));

        addons.openAddAddonModal();
        QVERIFY(addons.detailsOpen());
        QVERIFY(addons.addMode());

        stremio::qt::AddonDetailsSyncState detailsState;
        detailsState.loading = false;
        detailsState.hasAddon = true;
        detailsState.addon = openSubtitles;
        detailsState.configurable = true;
        emit bridge.addonDetailsSynced(detailsState);
        QCOMPARE(addons.detailsName(), QStringLiteral("OpenSubtitles"));
        QVERIFY(addons.detailsConfigurable());
        QVERIFY(!addons.detailsIsInstalled());

        addons.closeDetails();
        QVERIFY(!addons.detailsOpen());

        emit bridge.profileSwitchedCleanup();
        QCOMPARE(addons.itemsModel()->count(), 0);
    }

    void settingsControllerTracksSyncedStateAndDefaults() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::SettingsController settings(&bridge);

        QVERIFY(settings.interfaceLanguageOptions().isEmpty());

        stremio::qt::SettingsBootstrapState bootstrap;
        bootstrap.interfaceLanguageOptions = {QStringLiteral("English"), QStringLiteral("Spanish")};
        emit bridge.settingsBootstrapped(bootstrap);
        QCOMPARE(settings.interfaceLanguageOptions().size(), 2);

        stremio::qt::SettingsSyncState sync;
        sync.interfaceLanguage = QStringLiteral("Spanish");
        sync.subtitlesLanguage = QStringLiteral("English");
        sync.audioLanguage = QStringLiteral("English");
        sync.hardwareAcceleration = true;
        sync.bingeWatching = true;
        sync.discordRpcEnabled = false;
        sync.hideSpoilers = true;
        sync.gamepadSupport = false;
        sync.traktAuthenticated = true;
        sync.streamingServerUrls = {QStringLiteral("https://server.example:11470")};
        sync.streamingHttpsEndpoint = QStringLiteral("https://remote.example");
        sync.streamingTranscodeProfile = QStringLiteral("Disabled");
        emit bridge.settingsSynced(sync);
        QCOMPARE(settings.interfaceLanguage(), QStringLiteral("Spanish"));
        QVERIFY(settings.hardwareAcceleration());
        QVERIFY(settings.bingeWatching());
        QVERIFY(settings.hideSpoilers());
        QVERIFY(settings.traktAuthenticated());
        QCOMPARE(settings.streamingServerUrls().size(), 1);
        QCOMPARE(settings.streamingHttpsEndpoint(), QStringLiteral("https://remote.example"));

        stremio::qt::StreamingServerConfigState config;
        config.cacheSize = QStringLiteral("10 GB");
        config.seeding = true;
        config.dht = false;
        config.pex = true;
        config.lsd = false;
        config.serverVersion = QStringLiteral("2.0.0");
        // Rust sends display labels; the picker expects normalized ids.
        config.torrentProfile = QStringLiteral("Ultra Fast");
        emit bridge.streamingServerConfigUpdated(config);
        QCOMPARE(settings.cacheSize(), QStringLiteral("10 GB"));
        QVERIFY(settings.seedingEnabled());
        QVERIFY(!settings.dhtEnabled());
        QVERIFY(settings.pexEnabled());
        QCOMPARE(settings.torrentProfile(), QStringLiteral("ultrafast"));

        emit bridge.torrentCacheSizeUpdated(QStringLiteral("20 GB"));
        QCOMPARE(settings.cacheSize(), QStringLiteral("20 GB"));

        // Invokables without a live session are safe no-ops and keep
        // the synced state untouched.
        settings.setBingeWatching(false);
        settings.changeInterfaceLanguage(QStringLiteral("English"));
        settings.clearSearchHistory();
        settings.toggleTrakt();
        settings.exportData();
        settings.addStreamingServerUrl(QStringLiteral("https://example.com"));
        settings.applyCacheSettings(2.5);
        QVERIFY(settings.bingeWatching());
        QCOMPARE(settings.interfaceLanguage(), QStringLiteral("Spanish"));

        emit bridge.profileSwitchedCleanup();
        QCOMPARE(settings.interfaceLanguage(), QStringLiteral(""));
        // Bootstrap language options and the streaming-server config
        // are startup snapshots Rust does not re-send on a profile
        // switch, so they must survive the reset.
        QCOMPARE(settings.interfaceLanguageOptions().size(), 2);
        QCOMPARE(settings.cacheSize(), QStringLiteral("20 GB"));
        QVERIFY(settings.seedingEnabled());
        QCOMPARE(settings.torrentProfile(), QStringLiteral("ultrafast"));
        QCOMPARE(settings.serverVersion(), QStringLiteral("2.0.0"));
    }

    void mediaCardListModelDropsDuplicateWhenSnapshotShrinks() {
        stremio::qt::MediaCardListModel model;

        const auto makeCard = [](const QString& mediaId, const QString& title) {
            stremio::qt::MediaCardEntry card;
            card.mediaId = mediaId;
            card.title = title;
            return card;
        };

        // Board catalogs can repeat an ID; shrinking [A, A, B] to
        // [A, B] must drop the surplus copy instead of stranding it.
        model.setCards({makeCard(QStringLiteral("a"), QStringLiteral("A1")),
                        makeCard(QStringLiteral("a"), QStringLiteral("A2")),
                        makeCard(QStringLiteral("b"), QStringLiteral("B"))});
        QCOMPARE(model.count(), 3);

        model.setCards(
            {makeCard(QStringLiteral("a"), QStringLiteral("A1")), makeCard(QStringLiteral("b"), QStringLiteral("B"))});
        QCOMPARE(model.count(), 2);
        QCOMPARE(model.data(model.index(0), stremio::qt::MediaCardListModel::MediaIdRole).toString(),
                 QStringLiteral("a"));
        QCOMPARE(model.data(model.index(1), stremio::qt::MediaCardListModel::MediaIdRole).toString(),
                 QStringLiteral("b"));
        QCOMPARE(model.data(model.index(1), stremio::qt::MediaCardListModel::TitleRole).toString(),
                 QStringLiteral("B"));
    }

    void managesProfilesAndDataExportControllerState() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::ProfilePickerController picker(&bridge);
        stremio::qt::AuthController auth(&bridge);

        stremio::qt::ProfileEntry owner;
        owner.id = QStringLiteral("master-1");
        owner.name = QStringLiteral("Main");
        owner.isMaster = true;
        owner.selected = true;
        owner.hasPin = false;

        stremio::qt::ProfileEntry kids;
        kids.id = QStringLiteral("sub-2");
        kids.name = QStringLiteral("Kids");
        kids.hasPin = true;
        kids.canManageAddons = false;

        stremio::qt::CloudProfilesState cloudState;
        cloudState.profiles = {owner, kids};
        cloudState.isMasterAccount = true;
        cloudState.canManageProfiles = true;
        cloudState.maxProfiles = 5;
        cloudState.activeProfileId = owner.id;

        emit bridge.cloudProfilesUpdated(cloudState);
        QCOMPARE(picker.profiles()->count(), 2);
        QCOMPARE(picker.selectedProfileId(), owner.id);
        QCOMPARE(picker.selectedProfileName(), QStringLiteral("Main"));
        QCOMPARE(picker.activeProfileName(), QStringLiteral("Main"));
        QVERIFY(picker.isMasterAccount());
        QVERIFY(picker.canManageProfiles());
        QCOMPARE(picker.maxProfiles(), quint32 {5});
        QCOMPARE(picker.activeProfileId(), owner.id);

        emit bridge.profilePickerStateUpdated(true, false, QString());
        QVERIFY(picker.open());

        emit bridge.profileManagerMessageReceived(QStringLiteral("Profile created"));
        QCOMPARE(picker.managerMessage(), QStringLiteral("Profile created"));
        QVERIFY(!picker.managerIsSuccess());

        emit bridge.profileManagerMessageReceived(QStringLiteral("PIN is incorrect"));
        QCOMPARE(picker.managerMessage(), QStringLiteral("PIN is incorrect"));
        QVERIFY(!picker.managerIsSuccess());

        picker.clearManagerMessage();
        QVERIFY(picker.managerMessage().isEmpty());

        // PIN policy is enforced upstream: an invalid PIN is submitted
        // without any local validation message.
        picker.updateProfile(kids.id, kids.name, QStringLiteral("12a"), false, true, 0, QString());
        QVERIFY(picker.managerMessage().isEmpty());
        QVERIFY(!picker.loading());

        // Logout closes the picker cleanly.
        emit bridge.loggedOut();
        QVERIFY(!picker.open());

        emit bridge.dataExportSynced(false, 3, QString());
        QVERIFY(!auth.dataExportLoading());
        QVERIFY(!auth.dataExportMessage().isEmpty());

        auth.clearDataExportMessage();
        QVERIFY(auth.dataExportMessage().isEmpty());
    }

    void profileIdleLockStateAndExpiry() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::ProfilePickerController picker(&bridge);

        stremio::qt::ProfileEntry owner;
        owner.id = QStringLiteral("master-1");
        owner.name = QStringLiteral("Main");
        owner.isMaster = true;
        owner.selected = true;

        stremio::qt::ProfileEntry kids;
        kids.id = QStringLiteral("sub-2");
        kids.name = QStringLiteral("Kids");
        kids.hasPin = true;

        const qint64 nowMs = QDateTime::currentMSecsSinceEpoch();
        stremio::qt::CloudProfilesState state;
        state.profiles = {owner, kids};
        state.isMasterAccount = true;
        state.activeProfileId = owner.id;
        state.profileLockTimeoutMs = 300'000;
        state.canEditProfileLockTimeout = true;
        state.idleLockEligible = true;
        // Last activity 10 minutes ago with a 5-minute timeout (sleep/wake gap).
        state.profileLockLastActivityMs = nowMs - 600'000;
        emit bridge.cloudProfilesUpdated(state);

        QVERIFY(picker.idleLockEligible());
        QVERIFY(picker.canEditProfileLockTimeout());
        QVERIFY(picker.canLockProfile());
        QCOMPARE(picker.profileLockTimeoutMs(), quint32 {300'000});

        // Wall-clock expiry fires even though the monotonic timer just started.
        QVERIFY(picker.evaluateIdleLock());

        // Playback suppresses expiry and refreshes activity.
        picker.setPlaybackActive(true);
        QVERIFY(!picker.evaluateIdleLock());
        picker.setPlaybackActive(false);
        QVERIFY(!picker.evaluateIdleLock());

        // Locked state is Rust-authoritative; closePicker is refused.
        emit bridge.profilePickerStateUpdated(true, true, QString());
        QVERIFY(picker.locked());
        QVERIFY(picker.open());
        QVERIFY(!picker.evaluateIdleLock());
        picker.closePicker();
        QVERIFY(picker.locked());
        QVERIFY(picker.open());

        // Unlock refreshes the idle window.
        emit bridge.profilePickerStateUpdated(false, false, QString());
        QVERIFY(!picker.locked());
        QVERIFY(!picker.evaluateIdleLock());

        // Sub-profile snapshot: timeout editor locked to the master.
        state.isMasterAccount = false;
        state.canEditProfileLockTimeout = false;
        emit bridge.cloudProfilesUpdated(state);
        QVERIFY(!picker.canEditProfileLockTimeout());

        // Disabled timeout never expires.
        state.profileLockTimeoutMs = 0;
        state.idleLockEligible = false;
        emit bridge.cloudProfilesUpdated(state);
        QVERIFY(!picker.idleLockEligible());
        QVERIFY(!picker.evaluateIdleLock());

        // Logout drops the stale profile list so lock affordances and
        // the selected-profile label cannot leak into signed-out UI.
        QVERIFY(picker.canLockProfile());
        emit bridge.loggedOut();
        QVERIFY(!picker.canLockProfile());
        QCOMPARE(picker.profiles()->count(), 0);
        QVERIFY(picker.selectedProfileName().isEmpty());
    }

    void profileManagerFailureClearsLoadingAndSurfacesError() {
        // Successful dispatch without a live Rust session, so the
        // pending-operation paths run deterministically. (The suite's
        // one real-session boot test cannot be followed by a second
        // in-process session start.)
        stremio::qt::BridgeClient bridge;
        bridge.setForcedDispatchResultForTest(true);
        stremio::qt::ProfilePickerController picker(&bridge);

        emit bridge.profilePickerStateUpdated(true, false, QString());
        QVERIFY(picker.open());

        // Dispatch succeeds: the operation stays pending (loading,
        // nonzero submitted id) until its own completion or error
        // arrives. An unrelated profile snapshot settles the spinner
        // but not the pending ID.
        picker.createProfile(QStringLiteral("Kids"), true, QString(), true, 0, QString());
        QVERIFY(picker.loading());
        const quint64 createOperationId = picker.lastSubmittedOperationId();
        QVERIFY(createOperationId != 0);

        stremio::qt::CloudProfilesState snapshot;
        snapshot.isMasterAccount = true;
        snapshot.canManageProfiles = true;
        emit bridge.cloudProfilesUpdated(snapshot);
        QCOMPARE(picker.lastSubmittedOperationId(), createOperationId);

        // A failed create/update/delete arrives as a manager message: it
        // must clear the loading state left by the submitted operation and
        // show the error in the picker instead of spinning forever.
        emit bridge.profileManagerMessageReceived(QStringLiteral("Could not create profile: name too short"));
        QVERIFY(!picker.loading());
        QCOMPARE(picker.managerMessage(), QStringLiteral("Could not create profile: name too short"));
        QVERIFY(!picker.managerIsSuccess());
        QCOMPARE(picker.managerMessageOperationId(), createOperationId);

        // The pending operation was settled, so a retry is accepted and
        // stays pending until its failure surfaces the same way.
        picker.updateProfile(QStringLiteral("sub-2"), QStringLiteral("Kids"), QString(), true, true, 0, QString());
        QVERIFY(picker.loading());
        const quint64 updateOperationId = picker.lastSubmittedOperationId();
        QVERIFY(updateOperationId != 0);
        QVERIFY(updateOperationId != createOperationId);
        emit bridge.profileManagerMessageReceived(QStringLiteral("Could not update profile: offline"));
        QVERIFY(!picker.loading());
        QCOMPARE(picker.managerMessage(), QStringLiteral("Could not update profile: offline"));
        QCOMPARE(picker.managerMessageOperationId(), updateOperationId);

        picker.deleteProfile(QStringLiteral("sub-2"));
        QVERIFY(picker.loading());
        const quint64 deleteOperationId = picker.lastSubmittedOperationId();
        QVERIFY(deleteOperationId != 0);
        QVERIFY(deleteOperationId != updateOperationId);
        emit bridge.profileManagerMessageReceived(QStringLiteral("Could not delete profile: offline"));
        QVERIFY(!picker.loading());
        QCOMPARE(picker.managerMessage(), QStringLiteral("Could not delete profile: offline"));
        QCOMPARE(picker.managerMessageOperationId(), deleteOperationId);

        // The success acknowledgment also settles a pending operation
        // and exposes the completed operation to QML.
        QSignalSpy completedSpy(&picker, &stremio::qt::ProfilePickerController::managerOperationCompleted);
        picker.deleteProfile(QStringLiteral("sub-2"));
        QVERIFY(picker.loading());
        const quint64 completedOperationId = picker.lastSubmittedOperationId();
        QVERIFY(completedOperationId != 0);
        emit bridge.profileManagerOperationCompleted();
        QVERIFY(!picker.loading());
        QCOMPARE(picker.lastSubmittedOperationId(), quint64 {0});
        QCOMPARE(picker.completedOperationId(), completedOperationId);
        QCOMPARE(completedSpy.count(), 1);
        QCOMPARE(completedSpy.at(0).at(0).toULongLong(), static_cast<qulonglong>(completedOperationId));

        // Closing the picker retires the pending operation too,
        // mirroring the Rust claim consumed by close_profiles_manager.
        picker.updateProfile(QStringLiteral("sub-2"), QStringLiteral("Kids"), QString(), false, true, 0, QString());
        QVERIFY(picker.loading());
        QVERIFY(picker.lastSubmittedOperationId() != 0);
        picker.closePicker();
        QVERIFY(!picker.loading());
        QCOMPARE(picker.lastSubmittedOperationId(), quint64 {0});
    }
};

int main(int argc, char* argv[]) {
    try {
        if (stremio::bridge::run_crash_reporter_from_args()) {
            return 0;
        }
    } catch (const std::exception& error) {
        std::fprintf(stderr, "failed to run crash reporter: %s\n", error.what());
        return 1;
    }

    QGuiApplication app(argc, argv);
    BridgeSmokeTest test;
    return QTest::qExec(&test, argc, argv);
}

#include "test_bridge.moc"
