import pandas as pd

from sales import revenue_by_day


def test_revenue_is_added_up_for_each_day() -> None:
    day = pd.Timestamp("2026-12-01")
    sales = pd.DataFrame({"day": [day, day], "count": [2, 1], "price": [3.0, 4.0]})
    assert revenue_by_day(sales).to_dict() == {day: 10.0}
