#include "BridgeClient.h"

#include <QDir>
#include <QFileInfo>
#include <QQmlApplicationEngine>
#include <QQmlExtensionPlugin>
#include <QQuickWindow>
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

    void bootsAppSessionDeliversQueuedLoadingAndShutsDownOnClose() {
        QTemporaryDir dataHome;
        QVERIFY(dataHome.isValid());
        const QString isolatedRoot = dataHome.filePath(QStringLiteral("stremio-native"));
        QVERIFY(qputenv("STREMIO_DATA_DIR", isolatedRoot.toUtf8()));
        QVERIFY(qputenv("XDG_DATA_HOME", dataHome.path().toUtf8()));

        QQmlApplicationEngine engine;
        engine.loadFromModule(QStringLiteral("Stremio"), QStringLiteral("Main"));
        QVERIFY(!engine.rootObjects().isEmpty());

        auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().constFirst());
        QVERIFY(window != nullptr);

        auto* client = engine.singletonInstance<stremio::qt::BridgeClient*>(QStringLiteral("Stremio"),
                                                                            QStringLiteral("BridgeClient"));
        QVERIFY(client != nullptr);

        QSignalSpy loadingSpy(client, &stremio::qt::BridgeClient::loadingChanged);

        QTRY_VERIFY_WITH_TIMEOUT(client->sessionReady(), 20000);
        QVERIFY2(client->sessionError().isEmpty(), qPrintable(client->sessionError()));
        QTRY_VERIFY_WITH_TIMEOUT(!client->loading(), 5000);
        QVERIFY(client->loadingUiThreadVerified());
        QVERIFY(loadingSpy.count() >= 1);

        // Simulate clicking the window X button and verify AppSession shuts down cleanly.
        QVERIFY(window->close());
        QTRY_VERIFY_WITH_TIMEOUT(client->sessionShutDown(), 10000);
        QVERIFY(!client->sessionReady());
        QVERIFY2(client->sessionError().isEmpty(), qPrintable(client->sessionError()));

        const QDir appDataDir(isolatedRoot);
        const QFileInfo dbFile(appDataDir.filePath(QStringLiteral("stremio.db")));
        QVERIFY(dbFile.exists());
        QVERIFY(dbFile.size() > 0);

        const QFileInfo walFile(appDataDir.filePath(QStringLiteral("stremio.db-wal")));
        QVERIFY(!walFile.exists() || walFile.size() == 0);
    }
};

QTEST_MAIN(BridgeSmokeTest)

#include "test_bridge.moc"
