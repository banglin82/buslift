#!/usr/bin/env python3
"""Plot a buslift `decode-arinc429` time series, one panel per parameter.

Input is auto-detected by file suffix: ``.parquet`` (from ``--parquet``),
``.arrow`` / ``.feather`` / ``.ipc`` (from ``--arrow``), or ``.csv`` (from
``--csv``). The CSV is tidy long-format with columns ``t_s,label,param,value,
unit``; the columnar files add ``timestamp_ns`` and ``label_octal`` (3-digit
octal string, e.g. ``"203"``). This script groups by ARINC 429 label and draws a
value-vs-time subplot for each requested label.

Usage:
    # 1a) produce a Parquet file with buslift
    cargo run -p buslift-cli -- decode-arinc429 \\
        testdata/ch10/nasa/687200109140804.ch10 \\
        --icd testdata/ch10/nasa/Eqp_006_Air_Data_System.csv \\
        --icd testdata/ch10/nasa/Eqp_007_Radio_Altimeter.csv --parquet nasa.parquet

    # 1b) ...or a CSV
    cargo run -p buslift-cli -- decode-arinc429 \\
        testdata/ch10/nasa/687200109140804.ch10 \\
        --icd testdata/ch10/nasa/Eqp_006_Air_Data_System.csv \\
        --icd testdata/ch10/nasa/Eqp_007_Radio_Altimeter.csv --csv > nasa.csv

    # 2) plot it
    python3 plot_arinc429.py nasa.parquet nasa_flight.png   # or nasa.csv

By default it plots the six air-data / radio-altimeter parameters from the
in-repo NASA sample. Pass ``--labels`` (octal, comma-separated) to choose your
own, e.g. ``--labels 203,205,210``.

Requires: pandas, matplotlib, pyarrow (`pip install -r requirements.txt`).
"""
import argparse
from pathlib import Path

import pandas as pd
import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

# Default panels for the NASA air-data / radio-alt ICDs: label (octal) -> title.
DEFAULT_PANELS = {
    203: "Altitude (1013.25 mb)",
    205: "Mach",
    206: "Computed Air Speed",
    210: "True Air Speed",
    212: "Altitude Rate",
    164: "Radio Height",
}


def load(path: str) -> pd.DataFrame:
    """Read a decode-arinc429 export, choosing the reader by file suffix."""
    suffix = Path(path).suffix.lower()
    if suffix == ".parquet":
        df = pd.read_parquet(path)
    elif suffix in (".arrow", ".feather", ".ipc"):
        try:
            import pyarrow.ipc as pa_ipc

            with pa_ipc.open_file(path) as reader:
                df = reader.read_pandas()
        except Exception:
            df = pd.read_feather(path)
    elif suffix == ".csv":
        df = pd.read_csv(path)
    else:
        raise SystemExit(f"unsupported input '{path}' (use .parquet, .arrow/.feather/.ipc or .csv)")

    if "label_octal" in df.columns:
        # The octal string "203" names the label whose conventional value is
        # 0o203; matching on its int() reproduces the CSV's `label` column.
        df["label"] = df["label_octal"].astype(str).map(int)
    return df


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("input", help="export from `decode-arinc429` (--parquet, --arrow or --csv)")
    ap.add_argument("out", nargs="?", default="arinc429.png", help="output PNG")
    ap.add_argument(
        "--labels",
        help="comma-separated octal labels to plot (default: NASA air-data set)",
    )
    ap.add_argument("--title", default="buslift decode-arinc429", help="figure title")
    args = ap.parse_args()

    df = load(args.input)
    df["t_min"] = df["t_s"] / 60.0

    if args.labels:
        # Labels are the octal label codes read as decimal ints (e.g. 203).
        labels = [int(x) for x in args.labels.split(",")]
        names = dict(zip(df["label"], df["param"]))
        panels = {lbl: names.get(lbl, f"label {lbl}") for lbl in labels}
    else:
        panels = {k: v for k, v in DEFAULT_PANELS.items() if k in set(df["label"])}

    if not panels:
        raise SystemExit("no matching labels found in the input")

    n = len(panels)
    cols = 2 if n > 1 else 1
    rows = (n + cols - 1) // cols
    fig, axes = plt.subplots(rows, cols, figsize=(6.5 * cols, 3 * rows), squeeze=False)
    fig.suptitle(args.title, fontsize=14, fontweight="bold")

    flat = axes.flat
    for ax, (label, title) in zip(flat, panels.items()):
        sub = df[df["label"] == label].sort_values("t_s")
        unit = sub["unit"].iloc[0] if not sub.empty else ""
        ax.plot(sub["t_min"], sub["value"], lw=0.7, color="#1f77b4")
        ax.set_title(f"{title}  (label {label} oct)", fontsize=10)
        ax.set_ylabel(unit)
        ax.set_xlabel("time (min)")
        ax.grid(True, alpha=0.3)

    # Hide any unused panels.
    for ax in list(flat)[n:]:
        ax.axis("off")

    fig.tight_layout(rect=(0, 0, 1, 0.97))
    fig.savefig(args.out, dpi=130)
    print(f"wrote {args.out}  ({len(df)} samples, {df['label'].nunique()} labels)")


if __name__ == "__main__":
    main()
