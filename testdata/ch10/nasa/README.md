# NASA Tail 687 flight — IRIG 106 Chapter 10 (ARINC 429) sample

A real ~1:50h flight recording, distributed by [Data Bus Tools (FLIDAS)] as a
freely downloadable IRIG 106 Chapter 10 sample. The underlying flight data is
public-domain NASA data; Data Bus Tools converted it to a valid CH10 file
carrying the parameters as **ARINC 429** (data type `0x38`).

- **Flight:** four-engine short-haul regional jet, tail #687,
  Minneapolis–Saint Paul (MSP) → Cincinnati/Northern Kentucky (CVG),
  14 September 2001. Flight ~1:30h; recording ~1:50h.
- **Buses:** ARINC 429 only (no MIL-STD-1553). 105,986 packets / 1,775,232
  words across 44 labels, one TMATS and one Time packet.

## Files

| File | Description |
|------|-------------|
| `687200109140804.ch10` | The recording (16 MB). |
| `Eqp_002_Flight_Management_Computer.csv` | FLIDAS "simple" ICD — FMC params. |
| `Eqp_004_Inertial_Reference_System.csv` | FLIDAS ICD — IRS params. |
| `Eqp_006_Air_Data_System.csv` | FLIDAS ICD — Air Data (altitude, Mach, CAS/TAS, alt-rate…). |
| `Eqp_007_Radio_Altimeter.csv` | FLIDAS ICD — radio height. |
| `Eqp_029_ADDCS_and_EICAS.csv` | FLIDAS ICD — ADDCS/EICAS params. |
| `Generated_Arinc429_Test_Data.map` | FLIDAS ICD mapping (ICD ⇄ ARINC 429 subchannel). |
| `NASA_panel.panel` | FLIDAS instrument-panel visualization file (unused by buslift). |
| `UPSTREAM_readme.html` | The original Data Bus Tools readme shipped with the dataset. |

> The ICD `Length` column **includes the sign bit**; the CSVs use `.` as the
> decimal separator. `buslift decode-arinc429` translates these to the
> `arinc-429` crate's 1-based magnitude bounds automatically.

## Provenance & license

- **Original flight data:** NASA — *Flight Data For Tail 687*
  (<https://data.nasa.gov/dataset/Flight-Data-For-Tail-687/a5f6-xa73>),
  released by NASA to the general public. Public domain.
- **CH10 conversion + FLIDAS ICDs:** [Data Bus Tools], offered as a free public
  CH10 sample (<https://www.databustools.de/ch10_samples.html>). Converted via
  the XML CH10 Mapping (RCC 123-16 app. P/Q). Redistributed here unmodified for
  test/demo use, with attribution.

This dataset is **not** covered by the repository's Apache-2.0 license; it is
included for convenience and remains the property of its respective sources.

## Using it

```sh
# Framing / channel / time summary
cargo run -p buslift-cli -- ch10-info testdata/ch10/nasa/687200109140804.ch10

# Decode ARINC 429 words to engineering values via the shipped ICDs
cargo run -p buslift-cli -- decode-arinc429 testdata/ch10/nasa/687200109140804.ch10 \
  --icd testdata/ch10/nasa/Eqp_006_Air_Data_System.csv \
  --icd testdata/ch10/nasa/Eqp_007_Radio_Altimeter.csv

# Time series for plotting
cargo run -p buslift-cli -- decode-arinc429 testdata/ch10/nasa/687200109140804.ch10 \
  --icd testdata/ch10/nasa/Eqp_006_Air_Data_System.csv --csv > nasa_series.csv
```

[Data Bus Tools (FLIDAS)]: https://www.databustools.de/
[Data Bus Tools]: https://www.databustools.de/
