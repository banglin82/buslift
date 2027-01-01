# Example: plot-arinc429

Graph decoded ARINC 429 flight parameters straight from `buslift`.

`buslift decode-arinc429` emits a tidy long-format time series (one row per
decoded valid word) as CSV (`--csv`), Apache Parquet (`--parquet PATH`, Zstd) or
Apache Arrow IPC (`--arrow PATH`; `-` streams to stdout), so plotting is just
**decode → file → plot**. `plot_arinc429.py` auto-detects `.parquet`,
`.arrow`/`.feather`/`.ipc` or `.csv` input and draws one value-vs-time panel per
ARINC 429 label. The columnar files carry `timestamp_ns,t_s,label,label_octal,
param,value,unit`.

## Run it (in-repo NASA sample)

The repo ships a real NASA flight recording under
[`testdata/ch10/nasa/`](../../testdata/ch10/nasa/README.md) (regional jet,
MSP→CVG, 14 Sep 2001, recorded as ARINC 429).

```sh
pip install -r examples/plot-arinc429/requirements.txt

# 1) decode to a CSV time series
cargo run -p buslift-cli -- decode-arinc429 testdata/ch10/nasa/687200109140804.ch10 \
  --icd testdata/ch10/nasa/Eqp_006_Air_Data_System.csv \
  --icd testdata/ch10/nasa/Eqp_007_Radio_Altimeter.csv --csv > nasa.csv

# 2) plot it (defaults to the 6 air-data / radio-alt parameters)
python3 examples/plot-arinc429/plot_arinc429.py nasa.csv nasa_flight.png
```

Or via Parquet (smaller and typed; no CSV parsing):

```sh
cargo run -p buslift-cli -- decode-arinc429 testdata/ch10/nasa/687200109140804.ch10 \
  --icd testdata/ch10/nasa/Eqp_006_Air_Data_System.csv \
  --icd testdata/ch10/nasa/Eqp_007_Radio_Altimeter.csv --parquet nasa.parquet

python3 examples/plot-arinc429/plot_arinc429.py nasa.parquet nasa_flight.png
```

Result:

![NASA tail #687 flight parameters](nasa_flight.png)

The profile reads like a real flight: climb (~12 min) → cruise at ~33,000 ft /
Mach 0.73 / TAS ~420 kt → descent → landing (~105 min); radio height pins at the
altimeter's 5,500 ft ceiling during cruise.

## Choosing parameters

Each parameter is selected by its **octal** ARINC 429 label (as printed by
`decode-arinc429`). Pass `--labels` to pick your own:

```sh
# altitude (203), Mach (205), true airspeed (210)
python3 examples/plot-arinc429/plot_arinc429.py nasa.csv out.png --labels 203,205,210
```

| label (oct) | parameter | unit |
|---|---|---|
| 203 | Altitude (1013.25 mb) | ft |
| 205 | Mach | mach |
| 206 | Computed Air Speed | knots |
| 210 | True Air Speed | knots |
| 212 | Altitude Rate | ft/min |
| 164 | Radio Height | ft |

The same script works on any `decode-arinc429` CSV/Parquet/Arrow output (any recording +
ICD), not just the NASA sample.
