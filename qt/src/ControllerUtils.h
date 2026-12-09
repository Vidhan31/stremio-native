#pragma once

#include "BridgeClient.h"
#include "rust/cxx.h"

#include <QByteArray>
#include <QJSEngine>
#include <QQmlEngine>
#include <QString>

namespace stremio::qt {

inline rust::Str toRustStr(const QByteArray& bytes) {
    return rust::Str(bytes.constData(), static_cast<std::size_t>(bytes.size()));
}

template <typename Controller> Controller* createBridgeController(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    Q_UNUSED(jsEngine);
    if (qmlEngine == nullptr) {
        return new Controller(nullptr);
    }
    auto* bridge =
        qmlEngine->singletonInstance<BridgeClient*>(QStringLiteral("Stremio"), QStringLiteral("BridgeClient"));
    return new Controller(bridge);
}

} // namespace stremio::qt
