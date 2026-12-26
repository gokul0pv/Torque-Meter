# Smart Torque Meter

Check station for the Kilews KTM-150 digital torque meter (USB / FTDI virtual COM port, 19200 8N2).
Author: Gokul PV.

The menu is on top: Live, Program, Torque Meter, Analyse and Settings, with the state of the meter link
and the engineer's sign in beside it. The window works from 1000 x 620 up to a full HD screen.

## What it does

- **Live** (open to everyone): pick BU, Model and Station (type to search; the last station is
  remembered). The station's **jig name** shows, and one **SN box for each screwdriver** it uses,
  1 to 4. Type or scan the SNs in any order, Enter is not needed. **A reading only counts once
  every box holds its own SN**: with one missing, or the same SN in two boxes, the reading is
  shown but not counted, and the box that needs a scan is named. The SNs cannot change in the
  middle of a cycle, and are asked for again for every cycle.
  - *The large block at the left* says what to do now, with the last value the meter sent, very large,
    and Low, Set and Hi on a bar under it. It is blue while measuring, green for OK and red for NG.
    Every live line shows here, also those that are not counted.
  - *This cycle*: the screwdrivers are measured one after the other, each against **its own Low, Set and
    Hi**. Each counted reading fills the next cell (1 to 5 for each screwdriver, as the program
    says), then that screwdriver's average. **OK only when every reading and every average are
    inside Low … Hi**; one outside makes the cycle NG and the reason names it. Undo last and Reset cycle; today's OK and
    NG and the shift.
  - *Chart*: the averages of the station's **last 30 cycles**, one screwdriver at a time (it follows
    the one just measured; a click shows another), with the time under every point and the days below. A 31st cycle pushes the oldest off the chart; nothing saved is deleted.
    **Download CSV** saves the cycles on the chart.
  - OK writes the XML (NG too if Settings says so).
- **Program** (engineer password): BU › Model › Station tree with search and tick boxes (tick a parent
  for all its children): delete, copy to another BU/Model, export the ticked ones (or all, with none ticked) to a file, import from a file.
  A program holds the no. of screwdriver (1 to 4), jig name, unit, no. of count (1 to 5) and **a set,
  hi and low torque for each screwdriver**. `Save and add another` and `Duplicate` keep the values for the next station;
  BU and Model suggest names already in use; a station name that already has a jig elsewhere fills it in.
- **Torque Meter** (engineer): the Kilews KTM-150 itself, drawn as it looks. Click a key on it to see
  how that is set on the meter (the meter takes no commands; steps from its manual). RS-232 link
  (USB/FTDI COM port, 19200 8N2, listen only: port, follow the COM number, demo meter,
  connect/disconnect), Match the meter (unit, readings that count, PP mode seen, name in the XML) and
  what the meter sent with what happened to it. The switch `Raw lines` shows every line, decoded and
  as bytes. Changes apply at once.
- **Analyse** (engineer): every saved cycle of a program, one screwdriver at a time: Cp/Cpk, trend, every reading, histogram,
  table, CSV export.
- **Settings** (engineer): data folder, XML folder, XML on/off and OK only, shift times or a shift and
  date set by hand, password, Animations on/off (off for a slow PC), and **Dummy XML**: type every
  value by hand, each screwdriver's torques and readings, jig, SNs, time and date included, and save
  an XML where you choose. Average
  and shift are worked out as you type and can be changed; the status always follows the screwdrivers'
  readings and averages (for an NG file, type one outside Low … Hi). `Save settings` and `Undo changes` work
  only when something changed.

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
The line carries no unit: set the meter's unit on the Torque Meter tab.

## Files

- `smart_torque_meter.json` beside the exe (or `%LOCALAPPDATA%\SmartTorqueMeter`): settings.
- Data folder: `programs.json`, `history/history_YYYY-MM.csv` (OK and NG cycles), `logs/raw_*.log`,
  `XMLFiles_unsent/` (cycles whose XML folder was unreachable; sent first when it is back). A cycle that could not be added to its month's
  history (file open elsewhere) is tried again; at closing it goes to `history_YYYY-MM_more.csv`,
  which is read like the others.
- XML folder: `<Station>.xml` (name as typed; what Windows forbids in a file name, `\ / : * ? " < > |`,
  becomes `_`: `I/O_CARD` gives `I_O_CARD.xml`, with `I/O_CARD` inside); a station whose file is still there gets one more
  `<LogEntry>`. UTF-8 with declaration, CRLF, indented. Since 1.6, for each screwdriver the station uses:
  BU, Model, Station, Jig_Name, No_of_Screwdriver (the same every time), then its block, every name ending
  with its number (`_1` to `_4`): Screwdriver_SN_1, Torque_Unit_1, Set_Torque_1, Hi_Torque_1,
  Low_Torque_1, No_of_Count_1, Torque_1st_1 … Torque_5th_1, Average_Torque_1, Screwdriver_Status_1
  (OK or NG). After the last one: Status (`OKALL` when every screwdriver is OK, else `NG`), Shift, Shift_Date,
  Date_Time, Device. A screwdriver the station does not use is left out; readings above the no. of
  count are empty. In 1.5 the station stood only once, at the top. Up to 1.4 the names of screwdriver 1 had no number and unused ones were there,
  empty: a program that reads these files must know the new names. Settings: XML on/off, and OK only
  (off = NG cycles get an XML with Status NG).
- CSV (history, Analyse and the last 30 cycles): one row for each cycle. Date_Time, BU, Model,
  Station, Unit, Set, Hi, Low, Count, 1st_Torque … 5th_Torque, Average_Torque, Status, XML,
  Screwdriver_SN, Shift, Shift_Date, then new in 1.2: Jig_Name, No_of_Screwdriver, Screwdriver_SN_2,
  Screwdriver_SN_3, then new in 1.3: Set_2, Hi_2, Low_2, 1st_Torque_2 … 5th_Torque_2,
  Average_Torque_2 and the same with `_3`, then new in 1.4: Screwdriver_SN_4 and the same with `_4`.
- Files of older versions load as they are: a program or cycle without a jig has an empty one, and
  one without a number of screwdrivers uses 1. A program of 1.2 uses its one torque for every
  screwdriver until others are typed.

## Build and test

```
build.bat                 -> dist\SmartTorqueMeter.exe (Rust GNU toolchain + mingw-binutils)
cargo test                -> parser (real captured bytes), cycle rules, shifts, exact XML bytes, files, XML re-send,
                             the real window without a screen: SN interlock, stations, last 30 cycles, programs,
                             and end to end (src/e2e_tests.rs): clicks and keys through every page, and that at
                             three window sizes nothing leaves the window or lies on something else
SmartTorqueMeter.exe --demo   demo meter, no hardware, for this launch only
```

Pictures of every screen at three window sizes, for looking at a change of the design:
`STM_PICTURES=/some/folder cargo test pictures -- --ignored`

`SMART_TORQUE_HOME` moves the settings file and default folders (tests, training PCs).

Who commits and how: [CONTRIBUTING.md](CONTRIBUTING.md).

## Credits

Made with [Slint](https://slint.dev) (royalty-free desktop licence attribution). LCD digits:
DSEG7 Classic by keshikan, SIL Open Font License 1.1 (`assets/DSEG-LICENSE.txt`).
Text: Figtree by Erik Kennedy, SIL Open Font License 1.1 (`assets/Figtree-LICENSE.txt`).
