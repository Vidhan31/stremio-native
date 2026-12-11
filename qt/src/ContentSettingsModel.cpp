#include "ContentSettingsModel.h"

namespace stremio::qt {
namespace {

bool entriesEqual(const ContentSettingsItemEntry& a, const ContentSettingsItemEntry& b) {
    return a.key == b.key && a.group == b.group && a.position == b.position && a.visible == b.visible &&
           a.customTitle == b.customTitle && a.defaultTitle == b.defaultTitle && a.effectiveTitle == b.effectiveTitle &&
           a.addonName == b.addonName && a.catalogType == b.catalogType && a.catalogId == b.catalogId &&
           a.transportUrl == b.transportUrl;
}

int indexOfKey(const QVector<ContentSettingsItemEntry>& items, const QString& key) {
    for (int i = 0; i < items.size(); ++i) {
        if (items.at(i).key == key) {
            return i;
        }
    }
    return -1;
}

bool matchesSearch(const ContentSettingsItemEntry& item, const QString& needle) {
    return item.effectiveTitle.contains(needle, Qt::CaseInsensitive) ||
           item.defaultTitle.contains(needle, Qt::CaseInsensitive) ||
           item.customTitle.contains(needle, Qt::CaseInsensitive) ||
           item.addonName.contains(needle, Qt::CaseInsensitive) ||
           item.catalogType.contains(needle, Qt::CaseInsensitive) ||
           item.catalogId.contains(needle, Qt::CaseInsensitive);
}

} // namespace

ContentSettingsModel::ContentSettingsModel(QObject* parent)
    : QAbstractListModel(parent) { }

int ContentSettingsModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_visibleItems.size());
}

QVariant ContentSettingsModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_visibleItems.size()) {
        return {};
    }
    const auto& item = m_visibleItems.at(index.row());
    const bool movesDisabled = searchActive();
    switch (role) {
        case KeyRole:
            return item.key;
        case GroupRole:
            return item.group;
        case PositionRole:
            return item.position;
        case VisibleRole:
            return item.visible;
        case CustomTitleRole:
            return item.customTitle;
        case DefaultTitleRole:
            return item.defaultTitle;
        case EffectiveTitleRole:
            return item.effectiveTitle;
        case AddonNameRole:
            return item.addonName;
        case CatalogTypeRole:
            return item.catalogType;
        case CatalogIdRole:
            return item.catalogId;
        case TransportUrlRole:
            return item.transportUrl;
        case CanMoveUpRole:
            return !movesDisabled && index.row() > 0;
        case CanMoveDownRole:
            return !movesDisabled && index.row() < m_visibleItems.size() - 1;
        case HasCustomTitleRole:
            return !item.customTitle.isEmpty();
        default:
            return {};
    }
}

QHash<int, QByteArray> ContentSettingsModel::roleNames() const {
    return {
        {KeyRole, "key"},
        {GroupRole, "group"},
        {PositionRole, "position"},
        {VisibleRole, "itemVisible"},
        {CustomTitleRole, "customTitle"},
        {DefaultTitleRole, "defaultTitle"},
        {EffectiveTitleRole, "effectiveTitle"},
        {AddonNameRole, "addonName"},
        {CatalogTypeRole, "catalogType"},
        {CatalogIdRole, "catalogId"},
        {TransportUrlRole, "transportUrl"},
        {CanMoveUpRole, "canMoveUp"},
        {CanMoveDownRole, "canMoveDown"},
        {HasCustomTitleRole, "hasCustomTitle"},
    };
}

int ContentSettingsModel::count() const {
    return static_cast<int>(m_visibleItems.size());
}

void ContentSettingsModel::setGroupItems(const QVector<ContentSettingsItemEntry>& items) {
    m_groupItems = items;
    rebuildVisible();
}

void ContentSettingsModel::setSearchQuery(const QString& query) {
    if (m_searchQuery == query) {
        return;
    }
    m_searchQuery = query;
    rebuildVisible();
}

void ContentSettingsModel::clear() {
    m_groupItems.clear();
    m_searchQuery.clear();
    applyVisibleItems({}, true);
}

bool ContentSettingsModel::searchActive() const {
    return !m_searchQuery.trimmed().isEmpty();
}

void ContentSettingsModel::rebuildVisible() {
    QVector<ContentSettingsItemEntry> next;
    const QString needle = m_searchQuery.trimmed();
    if (needle.isEmpty()) {
        next = m_groupItems;
    } else {
        next.reserve(m_groupItems.size());
        for (const auto& item : m_groupItems) {
            if (matchesSearch(item, needle)) {
                next.append(item);
            }
        }
    }
    const bool moveContextChanged = searchActive() != m_searchActiveApplied;
    m_searchActiveApplied = searchActive();
    applyVisibleItems(next, moveContextChanged);
}

// Keyed diff of the visible rows. Removals run back-to-front, reorders use
// beginMoveRows, insertions run front-to-back, and only rows whose field
// values actually changed emit dataChanged — except on structural changes,
// where every row is dirtied because the derived move roles depend on the
// final index and list size. The model is never reset, so scroll position
// and delegate focus survive rapid Move Up / toggle interactions from a
// customization dialog.
void ContentSettingsModel::applyVisibleItems(const QVector<ContentSettingsItemEntry>& next, bool moveContextChanged) {
    const int previousCount = count();
    QSet<int> dirtyRows;
    bool structuralChange = false;

    for (int i = m_visibleItems.size() - 1; i >= 0; --i) {
        if (indexOfKey(next, m_visibleItems.at(i).key) >= 0) {
            continue;
        }
        beginRemoveRows(QModelIndex(), i, i);
        m_visibleItems.removeAt(i);
        endRemoveRows();
        structuralChange = true;
    }

    // Selection-sort style moves over the surviving keys: each moved row
    // lands at its final index immediately and never moves again.
    QVector<QString> commonTarget;
    commonTarget.reserve(next.size());
    for (const auto& item : next) {
        if (indexOfKey(m_visibleItems, item.key) >= 0) {
            commonTarget.append(item.key);
        }
    }
    for (int i = 0; i < commonTarget.size(); ++i) {
        const int current = indexOfKey(m_visibleItems, commonTarget.at(i));
        if (current <= i) {
            continue;
        }
        if (beginMoveRows(QModelIndex(), current, current, QModelIndex(), i)) {
            const ContentSettingsItemEntry moved = m_visibleItems.takeAt(current);
            m_visibleItems.insert(i, moved);
            endMoveRows();
            dirtyRows.insert(i);
            structuralChange = true;
        }
    }

    for (int i = 0; i < next.size(); ++i) {
        if (indexOfKey(m_visibleItems, next.at(i).key) >= 0) {
            continue;
        }
        beginInsertRows(QModelIndex(), i, i);
        m_visibleItems.insert(i, next.at(i));
        endInsertRows();
        structuralChange = true;
    }

    for (int i = 0; i < next.size(); ++i) {
        if (!entriesEqual(m_visibleItems.at(i), next.at(i))) {
            m_visibleItems[i] = next.at(i);
            dirtyRows.insert(i);
        }
    }

    if (moveContextChanged || structuralChange) {
        // canMoveUp/canMoveDown depend on a row's final index and the
        // list size, so any structural change can flip them for rows
        // far from the edges too (e.g. two insertions at the front move
        // the previous first row to index 2). Dirty every row so all
        // delegates re-read those roles; non-structural updates above
        // keep the field-level dirty tracking.
        for (int i = 0; i < m_visibleItems.size(); ++i) {
            dirtyRows.insert(i);
        }
    }

    const QList<int> sortedDirty = dirtyRows.values();
    for (const int row : sortedDirty) {
        if (row >= 0 && row < m_visibleItems.size()) {
            emit dataChanged(index(row), index(row));
        }
    }

    if (count() != previousCount) {
        emit countChanged();
    }
}

} // namespace stremio::qt
