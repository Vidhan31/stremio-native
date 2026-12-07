#include "AuthController.h"
#include "BoardController.h"
#include "BridgeClient.h"
#include "DetailsController.h"
#include "DiscoverController.h"
#include "NavigationState.h"
#include "ProfilePickerController.h"
#include "SearchController.h"
#include "StremioIconProvider.h"
#include "StremioImageProvider.h"
#include "ThemeHelper.h"
#include "main.h"

#include <QColor>
#include <QDir>
#include <QFileInfo>
#include <QImage>
#include <QQmlEngine>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickWindow>
#include <QScopedPointer>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest/QTest>

#include <clocale>

Q_IMPORT_QML_PLUGIN(StremioPlugin)

class BridgeSmokeTest final : public QObject {
    Q_OBJECT

private slots:
    void initTestCase() { std::setlocale(LC_NUMERIC, "C"); }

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
            Stremio::Main mainWindow(&engine);
            QQuickWindow* window = &mainWindow;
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

            QQuickItem* contentItem = mainWindow.contentItem();
            QVERIFY(contentItem != nullptr);
            QQuickItem* splashPage = nullptr;
            QQuickItem* authPage = nullptr;
            QQuickItem* workspaceRow = nullptr;
            for (QQuickItem* child : contentItem->childItems()) {
                const QString cls = QString::fromLatin1(child->metaObject()->className());
                if (cls.contains(QStringLiteral("StartupSplashPage"))) {
                    splashPage = child;
                } else if (cls.contains(QStringLiteral("AuthPage"))) {
                    authPage = child;
                } else if (cls.contains(QStringLiteral("RowLayout"))) {
                    workspaceRow = child;
                }
            }
            QVERIFY(splashPage != nullptr);
            QVERIFY(authPage != nullptr);
            QVERIFY(workspaceRow != nullptr);
            QVERIFY(!splashPage->isVisible());
            QVERIFY(authPage->isVisible());
            QCOMPARE(authPage->size(), QSizeF(1320, 800));
            QVERIFY(!workspaceRow->isVisible());

            // Guest login -> workspace shell -> sign out/in returns cleanly to AuthPage with zero global errors.
            auth->guestLogin();
            QTRY_VERIFY_WITH_TIMEOUT(auth->guest(), 5000);
            QVERIFY(workspaceRow->isVisible());
            QVERIFY(!authPage->isVisible());

            auth->logout();
            QTRY_VERIFY_WITH_TIMEOUT(!auth->guest() && !auth->authenticated(), 5000);
            QVERIFY(authPage->isVisible());
            QVERIFY(!workspaceRow->isVisible());
            QVERIFY2(client->globalError().isEmpty(), qPrintable(client->globalError()));
            QCOMPARE(nav->activeTab(), 0);

            // Closing the window must NOT shut down AppSession prematurely before Main & render thread exit.
            QVERIFY(window->close());
            QTest::qWait(150);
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

        QImage avatar(2, 2, QImage::Format_RGBA8888);
        avatar.fill(Qt::magenta);
        emit bridge.authUpdated(stremio::qt::AuthState {
            .authenticated = true,
            .guest = false,
            .email = QStringLiteral("viewer@example.com"),
            .avatarLetter = QStringLiteral("V"),
            .avatarUrl = QStringLiteral("https://example.com/avatar.png"),
            .avatarImage = avatar,
        });
        QVERIFY(auth.authenticated());
        QCOMPARE(auth.email(), QStringLiteral("viewer@example.com"));
        QCOMPARE(auth.avatarLetter(), QStringLiteral("V"));
        QVERIFY(auth.avatarSource().startsWith(QStringLiteral("image://stremio/avatar?v=")));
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

        // Stream provider filtering, ranking mode default, and AniList/Kitsu ratings.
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

        stremio::qt::RatingsEntry ratings;
        ratings.mediaId = QStringLiteral("tt02");
        ratings.anilist = QStringLiteral("88%");
        ratings.kitsu = QStringLiteral("85%");
        emit bridge.ratingsUpdated(ratings);
        QCOMPARE(details.anilist(), QStringLiteral("88%"));
        QCOMPARE(details.kitsu(), QStringLiteral("85%"));

        // Discover searchable catalog state syncs and resets on profile switch.
        stremio::qt::DiscoverController discover(&bridge);
        stremio::qt::DiscoverSyncState discoverState;
        discoverState.supportsSearch = true;
        discoverState.activeSearch = QStringLiteral("dune");
        emit bridge.discoverSynced(discoverState);
        QVERIFY(discover.supportsSearch());
        QCOMPARE(discover.activeSearch(), QStringLiteral("dune"));

        emit bridge.profileSwitchedCleanup();
        QVERIFY(!discover.supportsSearch());
        QVERIFY(discover.activeSearch().isEmpty());
        QCOMPARE(details.activeProvider(), QStringLiteral("All"));
        QCOMPARE(details.streamsModel()->count(), 0);

        stremio::qt::StremioIconProvider iconProvider;
        QSize iconSize;
        const QImage rendered =
            iconProvider.requestImage(QStringLiteral("home?color=ff7b5bf5"), &iconSize, QSize(32, 32));
        QVERIFY(!rendered.isNull());
        QCOMPARE(rendered.size(), QSize(32, 32));
    }
};

QTEST_MAIN(BridgeSmokeTest)

#include "test_bridge.moc"
