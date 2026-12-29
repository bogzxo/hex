#include "counter.hpp"

Counter::Counter(QWidget* parent) : QPushButton("Clicks: 0", parent) {
    connect(this, &QPushButton::clicked, this, &Counter::add);
}

void Counter::add() {
    count += 1;
    setText(QString("Clicks: %1").arg(count));
}
