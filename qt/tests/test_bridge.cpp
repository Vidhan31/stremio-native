#include "BridgeClient.h"

#include <QtTest/QTest>

class BridgeSmokeTest final : public QObject {
    Q_OBJECT

private slots:
    void connectsToRustAndRoundTripsPing() {
        stremio::qt::BridgeClient client;
        QVERIFY(!client.bridgeVersion().isEmpty());
        QVERIFY(!client.rustTarget().isEmpty());
        QVERIFY(client.greeting().contains(QStringLiteral("CXX")));

        const QString reply = client.ping(QStringLiteral("qt-ctest"));
        QCOMPARE(reply, QStringLiteral("Rust pong: qt-ctest"));
        QCOMPARE(client.lastPong(), reply);
    }
};

QTEST_MAIN(BridgeSmokeTest)

#include "test_bridge.moc"
