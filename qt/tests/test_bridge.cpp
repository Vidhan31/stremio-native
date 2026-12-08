#include "AddonsController.h"
#include "AuthController.h"
#include "BoardController.h"
#include "BridgeClient.h"
#include "CalendarController.h"
#include "DetailsController.h"
#include "DiscoverController.h"
#include "LibraryController.h"
#include "NavigationState.h"
#include "ProfilePickerController.h"
#include "SearchController.h"
#include "StremioIconProvider.h"
#include "StremioImageProvider.h"
#include "ThemeHelper.h"
#include "qt_bridge_cxx/lib.h"

#include <QColor>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickWindow>
#include <QScopedPointer>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QUrl>
#include <QtTest/QTest>

#include <clocale>
#include <cstdio>
#include <exception>
#include <limits>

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

            QQuickItem* contentItem = window->contentItem();
            QVERIFY(contentItem != nullptr);
            auto* splashPage = window->findChild<QQuickItem*>(QStringLiteral("startupSplashPage"));
            auto* authPage = window->findChild<QQuickItem*>(QStringLiteral("authPage"));
            auto* workspaceRow = window->findChild<QQuickItem*>(QStringLiteral("workspaceRow"));
            QVERIFY(splashPage != nullptr);
            QVERIFY(authPage != nullptr);
            QVERIFY(workspaceRow != nullptr);
            QVERIFY(!splashPage->isVisible());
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

        emit bridge.profileManagerMessageReceived(
            QStringLiteral("Profile deleted, but account and integration credential cleanup is pending."));
        QVERIFY(profiles.managerIsSuccess());
        QVERIFY(profiles.managerIsWarning());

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
        state.columnCount = 6;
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
        QCOMPARE(library.columnCount(), 6);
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
        QVERIFY(addons.canReorder());
        QCOMPARE(addons.itemsModel()->count(), 0);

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
        QVERIFY(!addons.canReorder());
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

    void managesProfilesAndDataExportControllerState() {
        stremio::qt::BridgeClient bridge;
        stremio::qt::ProfilePickerController picker(&bridge);
        stremio::qt::AuthController auth(&bridge);

        stremio::qt::ProfileEntry owner;
        owner.id = QStringLiteral("00000000-0000-0000-0000-000000000001");
        owner.name = QStringLiteral("Main");
        owner.role = QStringLiteral("Owner");
        owner.hasPin = false;

        stremio::qt::ProfileEntry kids;
        kids.id = QStringLiteral("00000000-0000-0000-0000-000000000002");
        kids.name = QStringLiteral("Kids");
        kids.role = QStringLiteral("Kids");
        kids.hasPin = true;

        emit bridge.localProfilesUpdated({owner, kids}, owner.id);
        QCOMPARE(picker.profiles()->count(), 2);
        QCOMPARE(picker.selectedProfileId(), owner.id);
        QCOMPARE(picker.selectedProfileName(), QStringLiteral("Main"));

        emit bridge.profilePickerStateUpdated(true, QString());
        QVERIFY(picker.open());

        emit bridge.profileManagerMessageReceived(QStringLiteral("Profile created"));
        QCOMPARE(picker.managerMessage(), QStringLiteral("Profile created"));
        QVERIFY(picker.managerIsSuccess());

        emit bridge.profileManagerMessageReceived(QStringLiteral("PIN is incorrect"));
        QCOMPARE(picker.managerMessage(), QStringLiteral("PIN is incorrect"));
        QVERIFY(!picker.managerIsSuccess());

        picker.clearManagerMessage();
        QVERIFY(picker.managerMessage().isEmpty());

        emit bridge.dataExportSynced(false, 3, QString());
        QVERIFY(!auth.dataExportLoading());
        QVERIFY(!auth.dataExportMessage().isEmpty());

        auth.clearDataExportMessage();
        QVERIFY(auth.dataExportMessage().isEmpty());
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
