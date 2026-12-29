// Deux choses que Quickshell 0.3 ne donne pas au QML :
// - rattacher une fenêtre à celle d'une autre application (protocole xdg-foreign) ;
// - connaître Ctrl et Maj pendant un glisser-déposer.
//
// API publiques de Qt et de libwayland seulement : aucune recompilation à chaque version de Qt.
#pragma once

#include <QQuickItem>
#include <QtQmlIntegration>

class WindowLink : public QQuickItem {
    Q_OBJECT
    QML_ELEMENT
    // Identifiant donné par le portail, sans son préfixe « wayland: ». Lu à l'ouverture.
    Q_PROPERTY(QString foreignParent MEMBER m_foreignParent NOTIFY foreignParentChanged)

public:
    using QQuickItem::QQuickItem;

    // Touches enfoncées en ce moment, en valeurs de Qt::KeyboardModifier.
    Q_INVOKABLE int modifiers() const;

signals:
    void foreignParentChanged();

protected:
    void itemChange(ItemChange change, const ItemChangeData &data) override;
    bool eventFilter(QObject *object, QEvent *event) override;

private:
    QString m_foreignParent;
};
