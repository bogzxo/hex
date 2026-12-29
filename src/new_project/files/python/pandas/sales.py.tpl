from pathlib import Path

import pandas as pd

DATA = Path(__file__).parent / "data"


def load(file: str = "sales.csv") -> pd.DataFrame:
    return pd.read_csv(DATA / file, parse_dates=["day"])


def revenue_by_day(sales: pd.DataFrame) -> pd.Series:
    return (sales["count"] * sales["price"]).groupby(sales["day"]).sum().rename("revenue")
