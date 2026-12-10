#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class ProfileListModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("ProfileListModel is owned by ProfilePickerController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        ProfileIdRole = Qt::UserRole + 1,
        NameRole,
        AvatarLetterRole,
        HasPinRole,
        CanManageAddonsRole,
        LockedRole,
        AvatarRole,
        GravatarRole,
        IsMasterRole,
        SelectedRole,
    };
    Q_ENUM(Role)

    explicit ProfileListModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setProfiles(const QVector<ProfileEntry>& profiles);

signals:
    void countChanged();

private:
    QVector<ProfileEntry> m_profiles;
};

} // namespace stremio::qt
