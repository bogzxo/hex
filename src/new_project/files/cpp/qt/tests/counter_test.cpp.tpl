#include <QTest>

#include "counter.hpp"

class CounterTest : public QObject {
    Q_OBJECT

private slots:
    void counts_clicks() {
        Counter counter;
        QTest::mouseClick(&counter, Qt::LeftButton);
        QCOMPARE(counter.text(), QString("Clicks: 1"));
    }
};

QTEST_MAIN(CounterTest)
#include "counter_test.moc"
