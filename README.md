# Smart Torque Meter

Check station for the Kilews KTM-150 digital torque meter (USB / FTDI virtual COM port, 19200 8N2).
Author: Gokul PV.

## What it does

- **Live** (open to everyone): type the **screwdriver SN** (Enter not needed), pick BU, Model and
  Station (type-to-search). The program's fixed values show (torque unit, set, hi, low torque,
  no. of count). Each live peak from the meter fills the next box (1st … 5th torque); no SN = the
  reading is not counted. **OK only when every reading and the average are inside Low … Hi**; one
  reading outside makes the cycle NG and the banner names it. OK writes the XML (NG too if Settings
  says so). Charts: this
  cycle, average of the last 30 cycles, spread.
- **Program** (engineer password): BU › Model › Station tree with search and tick boxes (tick a parent
  for all its children): delete, copy to another BU/Model, export to a file, import from a file.
- **Torque Meter** (engineer): the Kilews KTM-150 itself, drawn as it looks (live LCD, GOOD/NG
  lamps). Click a key on it to see how that is set on the meter (the meter takes no commands; steps
  from its manual). RS-232 link (USB/FTDI COM port, 19200 8N2, listen only: port, follow the COM
  number, demo meter, connect/disconnect), Match the meter (unit, readings that count, PP mode seen,
  auto clear, output speed, name in the XML) and every line the meter sent with what happened to it.
  Changes apply at once.
- **Analyse** (engineer): every saved cycle of a program — Cp/Cpk, trend, every reading, histogram,
  table, CSV export.
- **Raw** (engineer): every line the meter sent, decoded and as bytes.
- **Settings** (engineer): data folder, XML folder, port, meter unit, direction, shift times or a shift
  and date set by hand, password, demo meter, and **Dummy XML** (type every value by hand, time and
  date included, and save an XML where you choose).

Shifts: A 07:01–15:00, B 15:01–23:00, C 23:01–07:00 (07:00 itself is still C); the shift date is the
calendar date. Both go into the XML and the history.

Default engineer password: `admin` (change it in Settings).

## The meter's data

The KTM manual documents no PC commands and no line layout; the app only listens. The layout below
was captured from the real meter on 2026-12-11:

```
18 | 3-char record field | 0E | ' ' sign, value right-aligned in 5 | ' ' 0F | 6 spaces | 0D
```

A blank record field is a live peak; digits (001…800) are stored records sent with MEM/OUTPUT
(not counted). Lines a few ms apart are the C (stream) mode and are not counted either. `+` is CW.
The line carries no unit: set the meter's unit in Settings.

## Files

- `smart_torque_meter.json` beside the exe (or `%LOCALAPPDATA%\SmartTorqueMeter`): settings.
- Data folder: `programs.json`, `history/history_YYYY-MM.csv` (OK and NG cycles), `logs/raw_*.log`,
  `XMLFiles_unsent/` (cycles whose XML folder was unreachable; sent first when it is back).
- XML folder: `<Station>.xml` (name as typed); a station whose file is still there gets one more
  `<LogEntry>`. CRLF, no declaration. Fields: BU, Model, Station, Screwdriver_SN, Torque_Unit,
  Set_Torque, Hi_Torque, Low_Torque, No_of_Count, Torque_1st … Torque_5th, Average_Torque, Status,
  Shift, Shift_Date, Date_Time, Device.
  Settings: XML on/off, and OK only (off = NG cycles get an XML with Status NG).

## Build and test

```
build.bat                 -> dist\SmartTorqueMeter.exe (Rust GNU toolchain + mingw-binutils)
cargo test                -> parser (real captured bytes), cycle rules, shifts, exact XML bytes, files, XML re-send
SmartTorqueMeter.exe --demo   demo meter, no hardware
```

`SMART_TORQUE_HOME` moves the settings file and default folders (tests, training PCs).

## Credits

Made with [Slint](https://slint.dev) (royalty-free desktop licence attribution). LCD digits:
DSEG7 Classic by keshikan, SIL Open Font License 1.1 (`assets/DSEG-LICENSE.txt`).
