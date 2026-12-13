# Clock pacing

This document describes how the clocked bit-bang engines time their clock, and why.
It also gives the measurements of the clock on the wire.
The engines are:

- SWD: `src/swd/SwdBitBang.h`
- JTAG bit-bang: `src/jtag/JtagBitBang.h` (the JTAG fast path uses SPI and DMA, see [JTAG fast path](usb-device.md#jtag-fast-path))
- cJTAG (IEEE 1149.7 OScan1) on TCKC and TMSC: `src/jtag/OScan1Port.h`. Each JTAG bit has three TCKC cycles.
- RVSWD, the two-wire interface of the WCH-Link personality: `src/rvswd/RvSwdEngine.h`
- AVR ISP below the slowest SPI rate (562.5 kHz on the CH32V307): `src/avr/IspEngine.h`. From 562.5 kHz, the engine uses SPI2.

The one-wire (SDI) engine uses a hardware timer and DMA (see [wch-link.md](wch-link.md)). This document does not apply to it.
The debugWIRE engine (`src/avr/DebugWireEngine.h`) sends UART frames, not a clock. It sends each frame with the interrupts off, and each bit edge comes at a fixed time from the start of the frame. This document does not apply to it either.

## Requirement

In a clocked protocol, the target samples on a clock edge.
Code jitter changes only the clock phases, so the data stays correct while the frequency and the setup and hold times are in the limits.
But the rate on the wire must agree with the requested rate.
The rate must never be faster than the request, because a target can have a clock limit.

A design that adds the time of the code to each half period does not meet this requirement.
The time of the code changes with the core clock, the flash wait states and the compiler output.

## Design

Each edge comes at a deadline of the core cycle counter (DWT `CYCCNT`): the last deadline plus the half period.
`src/ClockPacer.h` has the pacer. The engines use it for each edge:

```cpp
pacer.wait(pins);    // until the deadline
pins.swclk(level);   // the edge
pacer.edge(pins);
```

The code between two edges runs inside the half period.
Thus the mean rate does not depend on the code, while the code of a half period is shorter than the half period.

### Late edges

An edge more than `pacing::lateSlackCycles` cycles after its deadline is late: 32 cycles on the STM32F1, 16 cycles on the STM32H5 (see [STM32H5](#stm32h5)).
This occurs when the code took the whole half period (for example a call of the background service), or when an interrupt came between the wait and the edge.
The next half period then starts at the edge.
Thus a late edge makes its own half period longer, and the clock does not catch up with shorter half periods.
This is the reason why the mean rate is never faster than the request.

The slack must be more than the normal time from a deadline to the counter read in `edge()`.
On the STM32F103 at 72 MHz, this time is up to about 20 cycles: one pass of the wait loop, the pin write, and the counter read.
An interrupt adds at least its entry and exit (24 cycles on the Cortex-M3), so the pacer sees each interrupt in this window.
An edge within the slack makes the next half period shorter by up to 32 cycles.

The edges have the jitter of the wait loop: up to one pass of it.
Thus single periods are shorter or longer than requested, but the mean is correct.
On the Mini, the shortest SWD period at 1 MHz was 880 ns with the member pacer and 846 ns with the local pacer (15 % shorter than the nominal 1000 ns).
The two measurements have different setups (sample rate and target), so a part of the difference is not from the code.

### Local pacer

In the SWD and JTAG engines, the pacer is a local variable of one engine operation, not a member of the engine.
Each SWD operation (a transfer or a sequence) has its own pacer, as each JTAG operation has.
The RVSWD engine keeps the pacer as a member.
The reason is the compiler: it assumes that a store to a GPIO register can change a `uint32_t` member.
Thus it loads and stores the deadline of a member pacer at each edge.
A local pacer keeps the deadline in a register.
The first half period of each operation is a full half period.
See [SWD pacer in registers](#swd-pacer-in-registers) for the effect on the rate.

### Alternatives

The design does not use these options:

- A timer that paces the clock, with DMA, as the one-wire engine does.
  SWD must read the ACK in the middle of a transfer and act on it (OK, WAIT, FAULT): a DMA table that is ready before the transfer does not fit.
  On the ST-Link/V2-1 and the mini clone, SWCLK (PA5) has no timer channel.
  A DMA transfer takes 80 to 210 ns on the Mini, and this must fit in the shortest clock phase.
- SPI for the data, as the JTAG fast path does.
  SWD needs SWDIO on MOSI and MISO, and SPI moves 8 bits at a time. The turnaround (1 bit) and the ACK (3 bits) do not fit this.
  Not all boards have the necessary wiring.
- Measured loop constants for each board and build.
  In this method, each half period waits a number of core cycles from a time stamp near its edge, minus a constant for the loop code.
  Each change of the code or the compiler needs a new measurement.
  The method was measured only for SWD at `delay` 1 on the Mini (`loopOverheadCycles = 24`).
  There, some SWD periods were shorter than requested, and RVSWD was up to 4.8 % faster than requested.
  JTAG did not subtract the loop code: TCK was 6 % to 40 % slower than requested.

## Limits

- The timed rate is limited by the code of the half periods.
  The pacer adds about 10 to 15 cycles to each edge.
  On the STM32F103, the code of a timed SWD half period is about 23 to 28 cycles.
  Thus a request of 1.8 MHz gives 1.3 to 1.56 MHz.
  The clock is never faster than the request. See [SWD pacer in registers](#swd-pacer-in-registers).
- The untimed SWD engine (`delay` 0 on the Mini, `swd::maxClockHz` and more in CMSIS-DAP on the STM32 boards, more than 2 MHz on the CH32V307) does not use the pacer.
  Its rate depends on the code and the NOP pads: 2.42 to 2.7 MHz on the Mini, 9.6 MHz on the CH32V307 (see [CH32V307 unrolled bits](#ch32v307-unrolled-bits)).
  On the STM32F103 boards, `delay` 0 is faster than the 1.85 MHz of the table.
  The CH32V307 and the STM32H5 run `delay` 0 timed at 1.85 MHz.
  On the CH32V307, a logic analyzer measured 1846.6 kHz, and a read of 32 KiB took 0.406 s.
  When `delay` 0 was untimed on the CH32V307, it gave 4.87 MHz, and a read of 32 KiB took 0.251 s.
  In CMSIS-DAP on the STM32 boards, the engine runs untimed only from `swd::maxClockHz` (3 MHz).
  The value is above the untimed rate. Thus the untimed engine is not faster than the request (median).
  On the CH32V307, a CMSIS-DAP request above 2 MHz runs untimed with NOP pads: about 2.0 to 9.6 MHz (median), near the request and at most 5 % faster (see [CH32V307 padded untimed engine](#ch32v307-padded-untimed-engine)).
  Only a slow core uses the untimed engine (`swd::runsUntimed()`): on the STM32H5, it gave 13 MHz, so the H5 is timed at all clocks.
- At 1 MHz, the JTAG engine makes one longer half period at each byte (the code of the next byte is longer than 36 cycles).
  The median period is correct, the mean rate is 92 % of the request.
- The Mini, the WeAct STM32H523 and the YD-CH32V307VCT6 (SWD only) are measured.
  The ST-Link/V2-1 is not measured.

## Measurements

### Setup

- Probe: Mini (STM32F103C8 at 72 MHz), an image with `MUPP_PERSONALITIES=versaloon,cmsis-dap,wch-link` and `-DMUPP_WCH_LINK_WCH_USB_ID=ON`, `app-8k`.
  "Loop constant" is the method with a measured loop constant (see [Alternatives](#alternatives)). "Pacer" is this design with the SWD pacer as a member of the engine (see [SWD pacer in registers](#swd-pacer-in-registers) for the local pacer).
- Target: WeAct STM32H523 on SWD. JTAG and RVSWD had no target: the probe clocks the frames also without a reply.
- Logic analyzer: Saleae Logic Pro 8 at 100 MS/s (10 ns resolution), SWDIO on channel 4, SWCLK and TCK on channel 5.
- Traffic:
  - SWD: `probe-rs read --chip STM32H523CC --protocol swd --speed <kHz> b32 0x08000000 64` (CMSIS-DAP personality)
  - JTAG: `openocd -c "adapter driver cmsis-dap" -c "transport select jtag" -c "adapter speed <kHz>" -c init -c shutdown`.
    Below 1125 kHz, the Mini uses the JTAG bit-bang engine.
  - RVSWD: `wlink status --chip CH32V20X --speed low|high` (WCH-Link personality)

`tools/analysis/clock_rate.py` calculates the rate from a raw CSV export of Logic 2.
It counts only runs of 30 or more consecutive bits with periods below 1.3 times the nominal period.
Thus the gaps between transfers, and the longer phases of an RVSWD frame, are not part of the rate.
It also prints the median and the shortest of all periods (gaps included), also when there is no run.

```sh
python3 tools/analysis/clock_rate.py digital.csv 1 1000
```

The nominal period is two half periods, each rounded up to full core cycles.
For example, 235 kHz gives 154 cycles for each half period: 4277.8 ns.

`tools/analysis/swd_timing.py` gives more SWD values from the same export, in the runs of consecutive bits:

- The high half period and the low half period of SWCLK: the median and the shortest.
- The SWDIO setup time: the time from an SWDIO change while SWCLK is low to the next rising edge. This is the setup time of the host writes.
- The count of SWDIO changes in the same sample as a rising edge. These changes are not in the setup time, because the export cannot tell a host write from a target change. At 500 MS/s, the target changes come in a later sample. Thus a count above 0 at 500 MS/s shows a setup time below 2 ns.
- The gaps between the runs, in groups by length. The short gaps are between two transfers in one USB packet. The long gaps are between two packets.

The arguments are the SWCLK column, the SWDIO column and the nominal period in ns:

```sh
python3 tools/analysis/swd_timing.py digital.csv 1 0 250
```

### Results

The rate is the mean over the runs. The percentage is against the nominal period, not against the request. "Shortest" is the shortest single period in the runs.

| Engine | Request | Nominal period | Loop constant | Pacer | Shortest, loop constant | Shortest, pacer |
|---|---|---|---|---|---|---|
| SWD | 100 kHz | 10000 ns | 99.5 kHz (−0.46 %) | 99.8 kHz (−0.16 %) | 9870 ns | 9840 ns |
| SWD | 235 kHz | 4277.8 ns | 233.6 kHz (−0.07 %) | 233.6 kHz (−0.06 %) | 4100 ns | 4100 ns |
| SWD | 500 kHz | 2000 ns | 495.3 kHz (−0.94 %) | 498.3 kHz (−0.33 %) | 1880 ns | 1810 ns |
| SWD | 1000 kHz | 1000 ns | 966.9 kHz (−3.31 %) | 995.6 kHz (−0.44 %) | 940 ns | 880 ns |
| SWD | 1800 kHz | 555.6 ns | 1788.9 kHz (−0.61 %) | 961.5 kHz (median) | 520 ns | 720 ns |
| JTAG | 100 kHz | 10000 ns | 94.0 kHz (−6.02 %) | 100.0 kHz (−0.01 %) | 10550 ns | 9960 ns |
| JTAG | 500 kHz | 2000 ns | 377.4 kHz (median) | 498.4 kHz (−0.33 %) | 2540 ns | 1970 ns |
| JTAG | 1000 kHz | 1000 ns | 606.1 kHz (median) | 1000.0 kHz (median) | 1650 ns | 990 ns |
| RVSWD | low (478 kHz) | 2111.1 ns | 478.2 kHz (+0.94 %) | 472.6 kHz (−0.24 %) | 2020 ns | 2000 ns |
| RVSWD | high (907 kHz) | 1111.1 ns | 943.4 kHz (+4.83 %) | 897.5 kHz (−0.28 %) | 970 ns | 1050 ns |

"Median" is the median of all periods, and "Shortest" in these rows is the shortest of all periods: with the loop constant, JTAG at 500 and 1000 kHz had no period below 1.3 times the nominal period. SWD at 1800 kHz with the pacer is limited by the code (see [Limits](#limits)).
The untimed SWD engine gave a median period of 400 ns (2.50 MHz) with the loop-constant build, and 370 ns (2.70 MHz) with the pacer build.

Findings:

- Up to 1 MHz, all engines are within 0.5 % of the request, and the mean rate is never faster than the request.
  With the loop constant, the error was −6 % to −40 % for JTAG and up to +4.8 % for RVSWD.
- The single periods spread by the jitter of the wait loop. At 1 MHz, the shortest SWD period was 880 ns in this measurement.
- A first version of the pacer had a smaller slack (16 cycles, then 12 cycles from the end of the wait), and more state for each edge.
  On the Mini, the normal delay was often above the slack, so the pacer started the deadlines again at many edges: SWD was 2 % slower at 100 kHz and 14 % slower at 235 kHz.
  The state for each edge made the code of a half period at 1 MHz longer than 36 cycles: SWD was 41 % slower.
  Thus the slack and the state for each edge matter. Measure the rate again after a change of the engines, the pacer or the core clock.

### SWD pacer in registers

With the pacer as a member of the SWD engine, timed SWD on the STM32F103 was limited to about 1 MHz.
The compiler loaded and stored the deadline at each edge (see [Local pacer](#local-pacer)).
This section compares the member pacer with the local pacer.

Measured on 2026-10-26 with the `mini-cmsis-dap` image (`app-8k`) on the Mini, and an STM32F103ZET6 as the target.
The Saleae Logic Pro 8 ran at 500 MS/s, with SWCLK on channel 6 and a glitch filter of 20 ns.
Each run read 1 KiB of the target flash with `probe-rs read --chip STM32F103ZE --protocol swd --speed <kHz>`.
"Member" is the member pacer, "Local" is the local pacer. The rate is the mean over the runs, against the nominal period.

| Request | Member | Local | Shortest period, local |
|---|---|---|---|
| 100 kHz | 99.8 kHz (−0.16 %) | 99.9 kHz (−0.07 %) | 9722 ns |
| 500 kHz | 498.9 kHz (−0.22 %) | 499.6 kHz (−0.09 %) | 1778 ns |
| 1000 kHz | 988.0 kHz (−1.20 %) | 999.8 kHz (−0.02 %) | 846 ns |
| 1200 kHz | 1199.2 kHz (−0.07 %) | 1198.6 kHz (−0.11 %) | 734 ns |
| 1500 kHz | 1000.0 kHz (median) | 1495.4 kHz (−0.31 %) | 610 ns |
| 1800 kHz | 972.8 kHz (median) | 1562.5 kHz (median) | 568 ns |

At 1800 kHz, the nominal period is 40 core cycles. Most periods with the local pacer are 46 cycles, some are 57 cycles: the code limits the clock.
The shortest single period is 41 cycles, so the clock is not faster than the request.

The code layout in the flash changes the code-limited rates.
In a second build with only other constants, a request of 1800 kHz gave 1.31 MHz (median period 764 ns), and the untimed engine gave 2.67 MHz.
A third build gave the values of the table again, and 2.45 MHz untimed.
The cause is probably the flash wait states and the alignment of the loops. This is not confirmed.

Thus CMSIS-DAP runs the untimed engine only from 3 MHz (`swd::maxClockHz`).
A lower limit of 1.85 MHz gave 2.4 to 2.7 MHz for a request of 1.85 or 2 MHz: faster than the request.
Measured with the third build:

| Request | Engine | Rate |
|---|---|---|
| 1850 kHz | timed | 1562.5 kHz (median), shortest period 568 ns |
| 2500 kHz | timed | 1562.5 kHz (median), shortest period 568 ns |
| 2999 kHz | timed | 1562.5 kHz (median), shortest period 568 ns |
| 3000 kHz | untimed | 2445.0 kHz (mean of the runs), shortest period 346 ns |
| 4000 kHz | untimed | 2325.6 kHz (median), shortest period 346 ns |

## STM32H5

This section gives the measurements on the STM32H5 at 250 MHz.
The SWD rows use the member pacer, except in the sections that name the local pacer.

### Setup

- Probe: WeAct STM32H523 (STM32H523CCU6 at 250 MHz), an image with the personalities `versaloon,cmsis-dap` (the `weacth523-dual` preset of that time).
- Target: STM32F103ZET6 on the 20-pin JTAG header, at its reset clock (8 MHz HSI).
- Logic analyzer: Saleae Logic Pro 8 at 500 MS/s (2 ns resolution), TMS and SWDIO on channel 4, TCK and SWCLK on channel 5.
  A glitch filter of 20 ns is on channel 5.
  Without it, the analyzer saw pulses of 6 ns on SWCLK at each rising edge of SWDIO: crosstalk in the wires to the analyzer.
- Traffic:
  - SWD: `probe-rs read --chip STM32F103ZE --protocol swd --speed <kHz> b32 0x08000000 256`
  - JTAG: `openocd -c "adapter driver cmsis-dap" -c "transport select jtag" -f target/stm32f1x.cfg -c "adapter speed <kHz>" -c "reset_config trst_and_srst" -c init -c "mdw 0x08000000 256" -c shutdown`.
    Set `adapter speed` after `target/stm32f1x.cfg`: the file sets 1000 kHz.
    After an SWD session, the STM32F103 stays in SWD mode. A pyOCD connect with `-O dap_protocol=jtag` sends the SWD-to-JTAG sequence.

All reads gave the same data at all clocks.
The STM32F103 permits TCK up to F_CPU / 6 (1.33 MHz at 8 MHz), so the JTAG reads at 4 MHz were out of its specification. They passed in this test.

### Results

The nominal period is two half periods, each rounded up to full core cycles (4 ns).

| Engine | Request | Nominal period | Rate (mean of the runs, against the nominal period) | Median of all periods | Shortest |
|---|---|---|---|---|---|
| SWD | 100 kHz | 10000 ns | 100.0 kHz (−0.01 %) | 10000 ns | 9972 ns |
| SWD | 235 kHz | 4256 ns | 234.7 kHz (−0.09 %) | 4260 ns | 4228 ns |
| SWD | 1000 kHz | 1000 ns | 998.6 kHz (−0.14 %) | 1000 ns | 978 ns |
| SWD | 1800 kHz | 560 ns | 1779.7 kHz (−0.34 %) | 564 ns | 538 ns |
| SWD | 4000 kHz | 256 ns | 3879.1 kHz (−0.69 %) | 262 ns | 234 ns |
| SWD | 12000 kHz | 88 ns | no run | 180 ns (5.6 MHz) | 152 ns |
| JTAG | 100 kHz | 10000 ns | 99.9 kHz (−0.12 %) | 9998 ns | 9982 ns |
| JTAG | 235 kHz | 4256 ns | 235.0 kHz (−0.00 %) | 4260 ns | 4234 ns |
| JTAG | 1000 kHz | 1000 ns | 1000.2 kHz (+0.02 %) | 1004 ns | 980 ns |
| JTAG | 4000 kHz | 256 ns | no run | 298 ns (3.4 MHz) | 250 ns |
| JTAG | 12000 kHz | 88 ns | no run | 204 ns (4.9 MHz) | 202 ns |

"No run": the code makes the periods longer than 1.3 times the nominal period. The code then limits the clock, and the clock is slower than the request.
The JTAG row at 1000 kHz is +0.02 %: this is in the resolution of the analyzer (2 ns in a period of 1000 ns).

Findings:

- Up to 4 MHz, the mean SWD rate is within 0.7 % of the nominal period, and never faster than the request.
  The rounding to full core cycles makes the nominal rate lower than the request: 2.3 % below at 4 MHz (3906 kHz), 0.8 % below at 1800 kHz (1786 kHz).
  Up to 1 MHz, JTAG is within 0.15 % of the request.
- The code of a timed SWD half period is about 22 cycles: a request of 12 MHz gives 5.6 MHz.
  This is with the member pacer. See [SWD pacer on the STM32H5](#swd-pacer-on-the-stm32h5) for the local pacer.
- The untimed SWD engine of the first test gave 13 MHz (median period 76 ns) at a request of 4 MHz.
  Thus the H5 does not use it (`swd::runsUntimed()`): the timed engine makes all clocks, also at `delay` 0 (1.85 MHz).
- With a slack of 32 cycles, JTAG at 4 MHz had high half periods of 60 ns and periods of 178 ns (5.6 MHz).
  The JTAG code is longer than a half period of 32 cycles at some edges. An edge late by less than the slack then made the next half period shorter.
  With a slack of 16 cycles, the shortest period at 4 MHz is 250 ns. The rates up to 1 MHz did not change.
- The JTAG bit-bang engine gives about 3.4 MHz at a request of 4 MHz, and 4.9 MHz at most.
  `jtag::bitBangMaxKHz` is only for the choice between the bit-bang engine and the SPI fast path. See [STM32H5 JTAG fast path](#stm32h5-jtag-fast-path) for the STM32H5 value.
- RVSWD on the STM32H5 is not measured.

### SWD pacer on the STM32H5

Measured on 2026-10-26 with the setup above, with the `weacth523-cmsis-dap` image.
The Saleae Logic Pro 8 had SWCLK on channel 7, with a glitch filter of 20 ns.
"Member" is the member pacer, "Local" is the local pacer.
The rate is the mean over the runs, against the nominal period. "Median" is the median of all periods.

| Request | Nominal period | Member | Local | Shortest period, local |
|---|---|---|---|---|
| 1000 kHz | 1000 ns | 998.9 kHz (−0.11 %) | 999.7 kHz (−0.03 %) | 968 ns |
| 2000 kHz | 504 ns | 1978.5 kHz (−0.28 %) | 1983.5 kHz (−0.03 %) | 472 ns |
| 4000 kHz | 256 ns | 3882.8 kHz (−0.60 %) | 3900.5 kHz (−0.15 %) | 232 ns |
| 5000 kHz | 200 ns | 4964.3 kHz (−0.71 %) | 4998.7 kHz (−0.03 %) | 180 ns |
| 6000 kHz | 168 ns | 5928.7 kHz (−0.40 %) | 5963.7 kHz (+0.19 %) | 134 ns |
| 8000 kHz | 128 ns | 4807.7 kHz (median) | 6024.1 kHz (median) | 134 ns |
| 10000 kHz | 104 ns | 5555.6 kHz (median) | 5208.3 kHz (median) | 136 ns |
| 20000 kHz | 56 ns | 6410.3 kHz (median) | 6097.6 kHz (median) | 136 ns |

Findings:

- Up to 6 MHz, the mean rate with the local pacer is within 0.2 % of the nominal period, and the mean is never faster than the request.
  Below the code limit, the error is smaller than with the member pacer: −0.15 % instead of −0.60 % at 4 MHz.
- At 6 MHz, the mean is 0.19 % above the nominal period (5952 kHz), but below the request.
  This comes from the filter of `tools/analysis/clock_rate.py`: it drops the long periods after a late edge, and keeps the shorter periods that follow.
- Single periods at 5 and 6 MHz are often shorter than the request.
  At 5 MHz, the code is almost a full half period (24 of 25 cycles).
  Thus many edges are late within the slack, and the next half period is then shorter (see [Late edges](#late-edges)).
  With the local pacer, 65 % of the periods at 5 MHz and 47 % at 6 MHz are shorter than the request. With the member pacer, these values were 16 % and 23 %.
  At 5 MHz, the median period is 192 ns (5.21 MHz). At 6 MHz, the shortest period is 134 ns (7.5 MHz, 20 % short).
- From 8 MHz, the code limits the clock to 5.2 to 6.1 MHz (median). With the member pacer, it was 4.8 to 6.4 MHz.
  The limit does not increase with the request: 8 MHz gave 6.0 MHz, but 10 MHz gave 5.2 MHz.
  The code limit on the STM32H5 changed less than on the STM32F103, and at 10 MHz it is lower than with the member pacer.
- All requests used the timed engine. All reads were correct.

### STM32H5 JTAG fast path

Measured on 2026-10-25 with the setup above, with the `cmsis-dap` personality of the `weacth523-dual` image.
The target ran at 64 MHz (`tools/hwtest/stm32f1_clock.tcl`).
Each run read 8 KiB of the target flash with OpenOCD. All reads gave the same data.

| Request | Engine | Measured TCK |
|---|---|---|
| 1000 kHz | bit-bang | 1000 kHz (periods of 992 ns and 1016 ns) |
| 2000 kHz | bit-bang | 1983 kHz (−0.85 %) |
| 3000 kHz | bit-bang | 2874 kHz (−4.2 %) |
| 3900 kHz | bit-bang | 3564 kHz (−8.6 %) |
| 4000 kHz | SPI | 3906 kHz, periods 254 ns to 258 ns |
| 8000 and 10000 kHz | SPI | 7812 kHz, period 128 ns |

The bit-bang rates at 2000 kHz to 3900 kHz are higher than the SPI speed of 1953 kHz.
Thus `jtag::bitBangMaxKHz` is 3000 on the STM32H5.
The shortest single bit-bang period at 3900 kHz was 246 ns, as in the bit-bang results above.
The SPI speed of 15.6 MHz is not measured: the STM32F103 permits TCK only up to F_CPU / 6 (10.6 MHz at 64 MHz).
Thus the firmware does not use 15.6 MHz (`jtag::spiMinShift` is 4 on the STM32H5).

## CH32V307

This section gives the SWD measurements on the CH32V307 at 144 MHz.
The CH32V307 has no DWT. The pacer uses the low word of the SysTick counter (`SysTick->CNT`), which runs at the core clock (`hw::CycleCounter` of ch32v00x-system, `src/board/CycleCounter.h`).
The QingKe V4F core has no counting `mcycle` CSR: on the YD-CH32V307VCT6, a debugger read of `mcycle` and `minstret` gave 0, also after 100 ms of run time.
[CH32V307 JTAG](#ch32v307-jtag) gives the JTAG measurements. RVSWD on the CH32V307 is not measured.

### Setup

- Probe: YD-CH32V307VCT6 (CH32V307VCT6 at 144 MHz), the `ydch32v307-cmsis-dap` image. SWCLK is PB13, SWDIO is PC11.
- Target: STM32F103ZET6 on SWD, at 64 MHz (`tools/hwtest/stm32f1_clock.tcl`), or at its reset clock (8 MHz HSI) for the reads of the SWCLK test.
- Logic analyzer: Saleae Logic Pro 8 at 500 MS/s (2 ns resolution), SWCLK on channel 5, SWDIO on channel 7.
  A glitch filter of 20 ns is on both channels.
- Traffic: OpenOCD with `interface/cmsis-dap.cfg` and `target/stm32f1x.cfg`, two reads of 32 KiB of SRAM (`dump_image`) in each session.
  The capture is 1 s long.

`tools/analysis/clock_rate.py` calculates the rate. The nominal period is two half periods of `ceil(144 MHz / (2 × request))` core cycles.

### Results

Measured on 2026-11-09. "Before" is the firmware with `swd::maxClockHz` at 3 MHz. "After" is the firmware with 4.5 MHz.
The rate is the mean over the runs. "(median)" means that the code makes each period longer than 1.3 times the nominal period, so there are no runs and the value is the median of all periods.

| Request | Before | After | Engine after the fix | Shortest period, after |
|---|---|---|---|---|
| 250 kHz | 249.8 kHz (−0.08 %) | — | timed | — |
| 1000 kHz | 999.5 kHz (−0.05 %) | — | timed | — |
| 2000 kHz | 2001.4 kHz (+0.07 %) | 2001.5 kHz (+0.07 %) | timed | 470 ns |
| 2500 kHz | 2480.5 kHz (−0.09 %) | — | timed | — |
| 2900 kHz | 2872.3 kHz (−0.28 %), median 2762 kHz | 2872.4 kHz (−0.27 %), median 2762 kHz | timed | 340 ns |
| 3000 kHz | 3979.4 kHz, untimed | 2717.4 kHz (median) | timed | 336 ns |
| 4000 kHz | 3980.2 kHz, untimed | 2487.6 kHz (median) | timed | 336 ns |
| 4400 kHz | — | 2439.0 kHz (median) | timed | 336 ns |
| 4500 kHz | — | 3979.1 kHz | untimed | 218 ns |
| 5000 to 20000 kHz | 4000.0 kHz (median), untimed | 4000.0 kHz (median) at 20000 kHz | untimed | 218 ns |

Findings:

- Up to 2.5 MHz, the mean rate is within 0.1 % of the nominal period.
- The code of a timed half period is about 26 cycles: the timed engine gives 2.76 MHz at most (median).
  The timed rate decreases when the request increases above this limit: 4 MHz gives 2.49 MHz, 4.4 MHz gives 2.44 MHz.
- At 2900 kHz, single periods of 340 ns are shorter than the nominal period of 347 ns (2 % short). These are the late edges of [Late edges](#late-edges).
- The untimed engine gives 4.0 MHz (median period 250 ns). The shortest period is 218 ns (4.6 MHz).
- Before the fix, the untimed engine ran from 3 MHz. Thus a request of 3 MHz gave 3.98 MHz, 33 % faster than the request.
  `swd::maxClockHz` was then 4.5 MHz on the RISC-V build. The value was above the untimed rate, with a margin for a change of the code layout.
  A request from 2.8 MHz to 4.5 MHz then gave the timed code limit (2.44 to 2.76 MHz).
- All reads were correct. `tools/hwtest/flash_benchmark.py` passed at 250 to 20000 kHz before the fix, and at 2000 to 20000 kHz after the fix.
  With the fix, the read of 32 KiB takes 0.26 s at 2000 kHz, 0.22 to 0.23 s at 3000 and 4000 kHz, and 0.16 s from 4500 kHz.
  The write takes 1.26 to 1.31 s from 1000 kHz: the flash of the STM32F103 limits it.

### PCLK2 at 144 MHz

Until [CH32V307 final rates](#ch32v307-final-rates), `swd::maxClockHz` was 4.5 MHz.
Thus the measurements at a request of 4500 kHz in this section and in the sections up to the final rates are for the untimed engine.
From the final rates to the padded untimed engine, a request of 4500 kHz gave the timed engine, and 11000 kHz or more gave the untimed engine.
Now each request above 2 MHz gives the untimed engine with NOP pads (see [CH32V307 padded untimed engine](#ch32v307-padded-untimed-engine)).

The results above are for PCLK2 at HCLK / 2 (72 MHz). The GPIO ports are on APB2.
Since 2026-11-14, PCLK2 is HCLK (144 MHz), so each GPIO access stalls the core for fewer cycles.
The ADC clock must be 14 MHz or less, and the slowest ADC clock from 144 MHz is 18 MHz.
Thus `BoardPower.cpp` sets PCLK2 to HCLK / 2 only while the ADC measures Vref (see [YD-CH32V307VCT6](boards.md#yd-ch32v307vct6-development-board)).

Measured on 2026-11-14 with the setup of [CH32V307](#ch32v307), with these changes:

- Target: STM32H523 on SWD at its reset clock.
- Logic analyzer: SWDIO on channel 0, SWCLK on channel 1.
- Traffic: two reads of 32 KiB of SRAM (`dump_image`) in each session.

| Request | Engine | PCLK2 72 MHz | PCLK2 144 MHz | Read 32 KiB, 72 MHz | Read 32 KiB, 144 MHz |
|---|---|---|---|---|---|
| 1000 kHz | timed | 999.1 kHz | 999.8 kHz | 0.425 s | 0.424 s |
| 2000 kHz | timed | 2001.7 kHz | 2001.7 kHz | 0.237 s | 0.236 s |
| 2900 kHz | timed | 2872.6 kHz | 2878.3 kHz | 0.195 s | 0.178 s |
| 4000 kHz | timed | 2404 kHz (median) | 3268 kHz (median) | 0.197 s | 0.173 s |
| 4500 to 20000 kHz | untimed | 3980.0 kHz | 5103.9 kHz | 0.139 s | 0.117 s |

Findings:

- The untimed engine is 28 % faster: the median period is 194 ns (high half period 112 ns, low half period 82 ns).
  The SWDIO setup time before the rising edge of SWCLK is 60 ns at minimum.
- The timed engine gives 3.27 MHz at most (median), not 2.76 MHz.
- At 2900 kHz, the shortest single period is 298 ns, 14 % shorter than the nominal period (347 ns). With PCLK2 at 72 MHz, it was 346 ns. These are [late edges](#late-edges).
- The JTAG TCK rates (1000 kHz bit-bang, 2250 to 9000 kHz SPI) did not change.
- All reads were correct.

## CH32V307 NOP pads

The untimed engine has a NOP pad at the end of each half period (`swd::untimedPadNopsOf()`).
The STM32 boards use 6 NOPs in each half (`swd::untimedPadNops`).
On the CH32V307, `board::SwdPins` sets the low-half pad to 0.
The high-half pad was also 0 until the unrolled bits (see [CH32V307 unrolled bits](#ch32v307-unrolled-bits)):

- At the time of this measurement, the untimed engine ran only for CMSIS-DAP requests from `swd::maxClockHz`. Thus its rate was not limited. Now these NOP pads are the pads of pad 0 of the [padded untimed engine](#ch32v307-padded-untimed-engine), and the higher pads add NOPs to them. The higher pads have no high-half pad (`paddedHighPadNops`), because their bit loops put code in the high half.
- The low-half pad gives the SWDIO setup time before the rising edge of SWCLK. Without it, the setup time is 18 ns at minimum.
- The target drives SWDIO after the rising edge. Without a low-half pad, the host reads SWDIO directly after the falling edge.
  Thus the target had about one high half period to drive SWDIO: 70 ns at minimum with the loop code. With 6 NOPs in each half, it had more than 104 ns.

Measured on 2026-11-14 with the setup of [PCLK2 at 144 MHz](#pclk2-at-144-mhz), at a request of 4500 kHz.
The high-half pad is 0 in all rows after the first.

| Low-half pad | Median rate | Shortest period | High half (median, shortest) | Low half (median) | SWDIO setup (shortest) | Read 32 KiB |
|---|---|---|---|---|---|---|
| 6, high-half pad 6 (before) | 5103.9 kHz | 194 ns (median) | 112 ns, 104 ns | 82 ns | 60 ns | 0.117 s |
| 3 | 7142.9 kHz | 130 ns | 78 ns, 62 ns | 62 ns | 40 ns | 0.095 s |
| 2 | 7575.8 kHz | 124 ns | 78 ns, 70 ns | 54 ns | 32 ns | 0.092 s |
| 1 | 7936.5 kHz | 116 ns | 78 ns, 62 ns | 48 ns | 26 ns | 0.090 s |
| 0 | 8474.6 kHz | 110 ns | 78 ns, 70 ns | 40 ns | 18 ns | 0.087 s |

Findings:

- All reads were correct. With the pad at 0, writes of 32 KiB of random data to SRAM (`load_image`, then `verify_image` and a read) were also correct, at 4500 kHz and at 1000 kHz.
- No SWDIO change was in the same sample as a rising edge of SWCLK.
- The target was the STM32H523 at its reset clock, with short wires. A long cable or a slower target can need a lower request: the timed engine then gives the clock.
- The STM32 code did not change: the disassembly of the Mini image is the same.

## CH32V307 unrolled bits

On the CH32V307, `board::SwdPins` sets `unrolledBits` (`swd::unrolledBits()`).
Pad 0 of the untimed engine then unrolls the request (8 bits), the ACK (3 bits) and the data (32 bits).
The padded engine keeps the loops (see [CH32V307 padded untimed engine](#ch32v307-padded-untimed-engine)).
Each bit has no loop code, and its bit position is a constant.
A read bit is SWCLK low, the load from `INDR`, SWCLK high, and 2 to 4 instructions that add the bit to the value.
These instructions and the NOPs of the high-half pad are in the high half period: an empty `asm` statement keeps the instructions there.
Without it, the compiler moved the code of all 32 bits to after the last bit, and the gap between two transfers increased from 3.3 µs to 4.7 µs.
The image is 1.5 KB larger. The timed engine does not change.

The unrolled bits have less code in the high half period.
Without a low-half pad, the host reads SWDIO directly after the falling edge (see [CH32V307 NOP pads](#ch32v307-nop-pads)).
Thus the high half period is the time that the target has to drive SWDIO.
The STM32H523 datasheet gives an SWDIO output valid time of 14 ns at most.
On the logic analyzer, SWDIO changed 8 to 10 ns after the rising edge.
The firmware keeps the shortest high half period before a read at 40 ns or more, for other targets and for cable delay.
A high-half pad of 2 NOPs does this.

Measured on 2026-11-14 with the setup of [PCLK2 at 144 MHz](#pclk2-at-144-mhz), at a request of 4500 kHz.
The low-half pad is 0 in all rows.

| Code | High-half pad | Median rate | High half before a read (shortest) | SWDIO setup (shortest) | Read 32 KiB | Write 32 KiB |
|---|---|---|---|---|---|---|
| Loop (before) | 0 | 8474.6 kHz | 70 ns | 18 ns | 0.087 s | 0.090 s |
| Unrolled, no `asm` | 0 | 13157.9 kHz | 22 ns | 20 ns | 0.081 s | 0.081 s |
| Unrolled, no `asm` | 3 | 10204.1 kHz | 42 ns | 18 ns | 0.089 s | - |
| Unrolled | 0 | 11111.1 kHz | 28 ns | 20 ns | 0.074 s | - |
| Unrolled | 2 | 9615.4 kHz | 48 ns | 18 ns | 0.079 s | 0.083 s |

Findings:

- All reads and writes were correct.
- In the last row, the high half period before a read is 48 ns at minimum and 50 to 56 ns (median), in the ACK and in the data bits.
- The timed rates did not change: 3268 kHz at a request of 4000 kHz and 2941 kHz (median) at 2900 kHz.
- The STM32 code did not change: the disassembly of the Mini image is the same.

## CH32V307 SWDIO direction

A transfer stores the SWDIO direction 3 times (read) or 4 times (write). Two of these stores change the direction.
Before, each store was a read-modify-write of `GPIOC->CFGHR` with the interrupts off (`hw::FastPin::setConfig()`).
Now `board::SwdPins::begin()` reads `CFGHR` once at the start of each operation, and calculates the word for SWDIO output and the word for SWDIO input.
Each direction store is then one store to `CFGHR`.

This is safe because no code changes the other pins of `CFGHR` during an operation:

- No interrupt handler configures a GPIO pin.
- The serial service of the UART bridge (`protocol::Background`) does not configure GPIO pins.
- The JTAG fast path (PC10, PC11) runs only between operations.

The RVSWD engine (`board::RvSwdPins`) uses the same pins, but it keeps the read-modify-write of `hw::FastPin`.
Its one-wire frame also changes the SWDIO field during the frame, and no RVSWD target was available to test the stored words.

Measured on 2026-11-14 with the setup of [PCLK2 at 144 MHz](#pclk2-at-144-mhz), at a request of 4500 kHz:

| Value | Before | One store |
|---|---|---|
| Transfer on the wire (median) | 4.936 µs | 4.860 µs |
| High half period of the turnaround (median) | 188 ns | 140 ns |
| Read 32 KiB | 0.079 s | 0.078 s |
| Write 32 KiB | 0.083 s | 0.082 s |

All reads and writes were correct. The timed rates did not change. The STM32 code did not change.

## CH32V307 final rates

This section gives the rates before the padded untimed engine. Since then, a request above 2 MHz runs untimed with NOP pads (see [CH32V307 padded untimed engine](#ch32v307-padded-untimed-engine)).

The SWD engine on the CH32V307 has these changes: PCLK2 at 144 MHz, `delay` 0 timed, the NOP pads of `board::SwdPins`, the unrolled bits, and the SWDIO direction with one store.
`swd::maxClockHz` is 11 MHz on the RISC-V build: the value is above the untimed rate (9.6 MHz, median), with a margin for a change of the code layout.

Measured on 2026-11-14 with the setup of [PCLK2 at 144 MHz](#pclk2-at-144-mhz).
Reads: two reads of 32 KiB of SRAM (`dump_image`) in each session. Writes: `load_image` of 32 KiB of random data, then `verify_image` and a read.

| Request | Engine | Median rate | Mean rate of the runs | Shortest period | Read 32 KiB | Write 32 KiB |
|---|---|---|---|---|---|---|
| 250 kHz | timed | 249.6 kHz | 249.9 kHz (−0.04 %) | 3882 ns | 1.584 s | - |
| 1000 kHz | timed | 1000.0 kHz | 999.4 kHz (−0.06 %) | 964 ns | 0.425 s | 0.425 s |
| 2000 kHz | timed | 2049.2 kHz | 2002.5 kHz (+0.12 %) | 470 ns | 0.234 s | - |
| 2900 kHz | timed | 2941.2 kHz | 2873.1 kHz (−0.24 %) | 300 ns | 0.178 s | - |
| 4000 kHz | timed | 3268.0 kHz | - | 298 ns | 0.173 s | - |
| 4500 kHz | timed | 2824.9 kHz | - | 298 ns | 0.178 s | - |
| 10000 kHz | timed | 3125.0 kHz | - | 298 ns | 0.165 s | - |
| 11000 kHz | untimed | 9615.4 kHz | 9360.1 kHz | 90 ns | 0.078 s | 0.082 s |
| 20000 kHz | untimed | 9615.4 kHz | 9360.1 kHz | 90 ns | 0.078 s | 0.082 s |

Findings:

- All reads and writes were correct. No SWDIO change was in the same sample as a rising edge of SWCLK.
- From 4000 to 10000 kHz, the code limits the timed engine to 2.8 to 3.27 MHz (median). Thus the gap between the timed limit and `swd::maxClockHz` is large: request 11000 kHz or more for the untimed engine.
- The untimed engine: SWDIO setup time 18 ns at minimum, high half period before a read 48 ns at minimum.
- Compared with the start (PCLK2 at 72 MHz, untimed 3.98 MHz), a read of 32 KiB at the fastest request takes 0.078 s instead of 0.139 s.
- Not measured again: the JTAG bit-bang rate (`jtag::bitBangMaxKHz`, 1000 kHz). The JTAG engine does not use the SWD code, and [PCLK2 at 144 MHz](#pclk2-at-144-mhz) measured it without change.
  `tools/hwtest/flash_benchmark.py` supports only STM32F1 targets, so the benchmark did not run.

## CH32V307 padded untimed engine

On the CH32V307, a CMSIS-DAP request above 2 MHz runs the untimed engine with extra NOPs in each half period, not the timed engine.
Before, a request from 3.3 MHz to less than 11 MHz gave the timed code limit, 2.8 to 3.27 MHz (median), and only 11 MHz or more gave the untimed rate.

The untimed engine does not read the cycle counter, and it does not catch up after a delay.
Thus an interrupt only makes a period longer.
The rate comes from the instructions of each half period, and each NOP is one core cycle.

- Pad 0 is the untimed engine with the [unrolled bits](#ch32v307-unrolled-bits), without extra NOPs.
  Its shortest period is 13 cycles at 144 MHz (90 ns, `untimedMinPeriodCycles` in `board::SwdPins`).
- The padded engine (pads from 1) keeps the bit loops, so each instance is small: 0.8 to 1.1 KB.
  An unrolled instance was 2.6 to 5.2 KB, and it grew by 330 bytes for each pad.
  The loop code is in the high half period, so the padded engine has no high-half pad (`paddedHighPadNops`).
  Pad 1 is the looped engine without extra NOPs, and pad p has p − 1 extra NOPs in each half period (`swd::extraNopsOfPad()`).
  Its shortest period is 14 + 2 × pad cycles (`paddedMinPeriodCycles`). Pad 1 is 16 cycles (9 MHz), pad 2 is 18 cycles (8 MHz).
  Pad 1 costs 1.3 KB of flash.
- `swd::untimedPadFor()` gives the pad with the shortest period nearest to the period of the request.
  The shortest period can be up to 5 % shorter than the request period (`swd::untimedFastPercent`), but not more.
  Thus the rate is near the request, and at most 5 % faster.
- Pads 1 to 8 have their own instance of the engine code.
- Pads from 9 use one instance with a NOP sled (`SwdPins::padSled()`): a jump into a row of NOPs before a return.
  The jump and the return add 8 cycles to a half period (`padSledCycles`), so this instance runs pad − 1 − 8 NOPs of the sled.
  The measured period of the sled is 1 cycle longer than the model: the jump costs 8.5 cycles in each half period (mean).
- A request with a half period of 36 cycles or more (2 MHz or less) stays timed (`untimedBelowHalfCycles`).
  Near its code limit, the timed engine makes single periods up to 11 % short: at 2618 kHz, the shortest period was 340 ns, and the request is 382 ns.
- The image is 56.7 KB, 13.6 KB more than before the padded engine. With an unrolled instance for each pad, it was 88 KB.
- `swd::maxClockHz` is now 3 MHz on all boards. The CH32V307 does not use it.

The values 13, 14 and 8 come from the wire.
Measure again after a change of the engine code, the compiler or the core clock.
The model must give the shortest period of each row of the table below, to 1 cycle.

Measured on 2026-11-15 with the setup of [PCLK2 at 144 MHz](#pclk2-at-144-mhz).
Reads: two reads of 32 KiB of SRAM in each session.
"Model" is the shortest period of the pad: 13 cycles at pad 0, else (14 + 2 × pad) cycles.
The analyzer has a resolution of 2 ns.

| Request | Engine | Model | Shortest period | Median rate | Mean rate | Read 32 KiB |
|---|---|---|---|---|---|---|
| 250 kHz | timed | - | 3904 ns | 249.5 kHz | 249.8 kHz | 1.584 s |
| 1000 kHz | timed | - | 952 ns | 1014.2 kHz | 999.0 kHz | 0.427 s |
| 1900 kHz | timed | - | 492 ns | 1893.9 kHz | 1888.5 kHz | 0.246 s |
| 2000 kHz | timed | - | 450 ns | 2000.0 kHz | 1998.6 kHz | 0.235 s |
| 2100 kHz | pad 27 (sled 18) | 472.2 ns | 478 ns | 2083.3 kHz | 2070.4 kHz | 0.229 s |
| 2500 kHz | pad 22 (sled 13) | 402.8 ns | 408 ns | 2439.0 kHz | 2418.0 kHz | 0.202 s |
| 3000 kHz | pad 17 (sled 8) | 333.3 ns | 338 ns | 2941.2 kHz | 2906.0 kHz | 0.174 s |
| 3500 kHz | pad 14 (sled 5) | 291.7 ns | 298 ns | 3333.3 kHz | 3306.6 kHz | 0.159 s |
| 4000 kHz | pad 11 (sled 2) | 250.0 ns | 256 ns | 3876.0 kHz | 3835.1 kHz | 0.142 s |
| 4500 kHz | pad 9 (sled 0) | 222.2 ns | 228 ns | 4347.8 kHz | 4292.4 kHz | 0.132 s |
| 4800 kHz | pad 8 | 208.3 ns | 206 ns | 4807.7 kHz | 4767.0 kHz | 0.125 s |
| 5000 kHz | pad 7 | 194.4 ns | 194 ns | 5154.6 kHz | 5105.0 kHz | 0.120 s |
| 6000 kHz | pad 5 | 166.7 ns | 166 ns | 6024.1 kHz | 5948.5 kHz | 0.109 s |
| 7000 kHz | pad 3 | 138.9 ns | 138 ns | 7142.9 kHz | 7125.4 kHz | 0.098 s |
| 8000 kHz | pad 2 | 125.0 ns | 124 ns | 7936.5 kHz | 7908.3 kHz | 0.093 s |
| 9000 kHz | pad 1 | 111.1 ns | 110 ns | 8474.6 kHz | 8508.6 kHz | 0.089 s |
| 10000 kHz | pad 1 | 111.1 ns | 110 ns | 8474.6 kHz | 8508.6 kHz | 0.089 s |
| 10500 kHz | pad 1 | 111.1 ns | 110 ns | 8474.6 kHz | 8508.6 kHz | 0.089 s |
| 10600 kHz | pad 0 | 90.3 ns | 90 ns | 9615.4 kHz | 9874.5 kHz | 0.082 s |
| 12000 kHz | pad 0 | 90.3 ns | 90 ns | 9615.4 kHz | 9874.5 kHz | 0.082 s |
| 20000 kHz | pad 0 | 90.3 ns | 90 ns | 9615.4 kHz | 9874.5 kHz | 0.083 s |

The mean rate is the mean of all periods below 1.3 times the longer of the request period and the median period.

Findings:

- All reads were correct. Writes of 32 KiB of random data (`load_image`, `verify_image` and a read) at 3000, 4800, 5000, 6000, 7000, 9000, 10000, 10600 and 12000 kHz were correct.
- In each padded row, the shortest period is not more than 5 % shorter than the request period. From pad 2, all bits have the same loop code, so the median is the shortest period or 1 cycle more.
  Thus the median rate is in 3 % of the request, from 2 MHz to 8 MHz. With the unrolled padded instances, which never had a period shorter than the request, it was 4 to 15 % below the request.
- At pad 1, the shortest period is 16 cycles, but most periods are 17 cycles (118 ns). Thus the median rate is 8.47 MHz, not 9 MHz. Without extra NOPs, the bits do not all have the same time: the high half period is 62 to 78 ns.
- In the pads 1 to 8, the shortest period agrees with the model to the resolution of the analyzer. In the sled pads, it is 1 cycle longer than the model.
- The requests from 8.55 MHz to 10.5 MHz give pad 1 (8.47 MHz median). Pad 0 (13 cycles, 11.08 MHz) is more than 5 % faster than these requests.
  From 10.55 MHz, the requests give pad 0 (9.6 MHz median). Without pad 1, the requests from 7.7 MHz to 10.5 MHz gave pad 2 (7.94 MHz).
- SWDIO setup time before the rising edge of SWCLK, shortest: 130 ns at 3000 kHz, 46 ns at 6000 kHz, 26 ns at pad 2, 18 ns at pad 1 and at pad 0 (the same as before). No SWDIO change was in the same sample as a rising edge.
- The time for the target to drive SWDIO (the high half period): 70 ns at minimum at pad 2, 62 ns at pad 1, 48 ns at pad 0.
- With USB traffic (a data stream into the CDC port, UART bridge at 2 Mbaud) at 3000, 4800, 5000, 6000, 7000, 10000 and 10600 kHz, the shortest periods did not change, and no period was more than 5 % shorter than the request period. The reads took about twice as long ([#33](https://github.com/OpenMUPP/OpenMUPP/issues/33)).
- Near its code limit, the timed engine makes short periods, and their count depends on the code layout (see [Late edges](#late-edges)).
  With this image, 1.3 % of the periods at 1900 kHz were more than 5 % short (492 ns at minimum), and 11 of 776805 at 2000 kHz (450 ns at minimum).
  With the image before pad 1, 2.2 % of the periods at 2000 kHz were short. With the image of the unrolled padded instances, 44 of 776805 periods were short at 2000 kHz, and 0.95 % at 1900 kHz.
- The STM32 code of the engine did not change: the disassembly of the SWD functions of the `mini-dual` and `weacth523-cmsis-dap` images is the same.

Two changes of the timed engine did not give a gain on the CH32V307. The firmware does not have them:

- One counter read for each half period, with the interrupts off from the last read of the wait to the edge ([#30](https://github.com/OpenMUPP/OpenMUPP/pull/30)).
  `csrrci` and `csrs` on `mstatus` cost more than the read of `SysTick->CNT`.
- Unrolled timed loops for the request, the ACK and the data ([#31](https://github.com/OpenMUPP/OpenMUPP/pull/31)).
  Each unrolled bit loads its constants again, and the code limit was 2.48 to 2.67 MHz.

## CH32V307 JTAG

Measured on 2026-11-09 and 2026-11-10 with the setup of [CH32V307](#ch32v307), with these changes:

- Target: the same STM32F103ZET6 on JTAG (TCK, TMS, TDI, TDO), at 64 MHz. The chain has two TAPs: the DAP (IR length 4) and the boundary-scan TAP (IR length 5).
- Logic analyzer on 2026-11-09: TCK on channel 5 and TMS on channel 7. TDI and TDO are not measured.
- Logic analyzer on 2026-11-10: TDO on channel 4, PB13 on channel 5, TMS on channel 6 and PC10 on channel 7.
- Traffic: OpenOCD reads 8 KiB of SRAM in each session.
- The checks of the JTAG-DP transfers of the firmware use `tools/hwtest/pyocd_jtag_test.py`, and raw `DAP_JTAG_IDCODE` and `DAP_Transfer` commands.
  OpenOCD does not use these transfers: it sends `DAP_JTAG_Sequence` for all scans (see [JTAG hardware test](cmsis-dap.md#jtag-hardware-test)).

### Results

| Request | Engine | Measured TCK | Shortest period |
|---|---|---|---|
| 100 kHz | bit-bang | 100.0 kHz (−0.01 %) | 9958 ns |
| 500 kHz | bit-bang | 500.1 kHz (+0.01 %) | 1970 ns |
| 1000 kHz | bit-bang | 1000.1 kHz (+0.01 %) | 970 ns |
| 1124 kHz | bit-bang | 1106.4 kHz (−0.12 %) | 872 ns |
| 1125 kHz | SPI | 1124.7 kHz | 886 ns |
| 2250 kHz | SPI | 2249.0 kHz | 442 ns |
| 4500 kHz | SPI | 4494.4 kHz | 218 ns |
| 9000 kHz | SPI | 8981.7 kHz | 104 ns |

The bit-bang rate at 1124 kHz is the nominal rate: a half period of 65 core cycles gives 1107.7 kHz.
A request of 1125 kHz or more selects the SPI.
The SPI rows include the bit-bang tail of each shift, so the mean is a little below the SPI rate.

`tools/hwtest/flash_benchmark.py` (JTAG, 32 KiB) passed all runs at 250 to 9000 kHz:

| kHz | Write s | Read s | Read KiB/s |
|---:|---:|---:|---:|
| 250 | 3.51 | 2.89 | 11.1 |
| 1000 | 2.19 | 1.64 | 19.5 |
| 2250 | 1.99 | 1.46 | 21.9 |
| 4500 | 1.92 | 1.39 | 23.1 |
| 9000 | 1.90 | 1.37 | 23.3 |

On 2026-11-09, with a wire as the link, `tools/hwtest/pyocd_jtag_test.py` passed at 1000, 2250, 4500 and 9000 kHz.
With a resistor as the link, it failed at the SPI speeds that were tested (see [TCK link](#tck-link)).

### TCK link

These tests used three links from PB13 to PC10. All tests used jumper wires to the target. The analyzer probes are given for each test.

| Link | OpenOCD | `tools/hwtest/pyocd_jtag_test.py` at SPI speeds |
|---|---|---|
| Resistor of 2.2 kΩ | Pass | Fail at 2250, 4500 and 9000 kHz: TMS crosstalk into the TCK link |
| Resistor of 330 Ω | - | Fail at 1125, 4500 and 9000 kHz without an analyzer probe on PC10. Pass at 1125 to 9000 kHz with a probe on PC10 |
| Wire | Pass | Pass at 2250, 4500 and 9000 kHz (2026-11-09) |

The resistor of 2.2 kΩ was fitted by mistake, in place of a resistor of 330 Ω to 470 Ω.
The value of 330 Ω to 470 Ω comes from a probe PCB design with short traces.
At 1000 kHz (bit-bang), pyOCD passed with all three links.

With the resistor of 2.2 kΩ, the analyzer showed the cause:

- SPI3 changed TMS 20 to 32 ns after the falling edge of TCK.
  The bit-bang engine changes TMS 118 to 130 ns after the falling edge.
- When TMS went from 0 to 1 during an SPI transfer, TCK had a high pulse of 2 to 6 ns.
  SPI3 counted the pulse as a clock edge, so the next TMS bits were one bit early.
  In a DP scan, the TAP then did not go to Update-DR, and the transfer failed.
- A DPACC scan had 42 counted edges instead of 41.
- With the TMS pin at 2 MHz output speed, `DAP_Transfer` passed at 1125 and 4500 kHz and failed at 9000 kHz.
  At 10 MHz output speed, there was no change.

The resistor and the capacitance of the wires make a slow edge on PC10.
A slow edge stays near the input threshold for a long time, so a small pulse from the TMS wire (PC11) on the neighbor pin is counted as a clock.

With the resistor of 330 Ω (2026-11-10):

- Probes on PB13 and TMS, no probe on PC10: raw `DAP_Transfer` commands showed no short pulses on PB13, and the TMS bits at each TCK edge were correct.
- Probes on PB13, PC10, TMS and TDO: no short pulses on PB13 or PC10. PC10 is approximately 4 ns after PB13.
- Raw `DAP_Transfer` commands to DP registers and AP registers passed at 1125 to 9000 kHz.
  A RAM test of 20 blocks of 8 KiB also passed at 1125, 4500 and 9000 kHz.
- Without an analyzer probe on PC10, pyOCD failed at 1125, 4500 and 9000 kHz ("core #0 is not halted").
  Some AP memory reads (DRW) after an AP write (TAR) returned incorrect data. This did not occur at each read.
- With an analyzer probe on PC10, pyOCD passed at 1000 to 9000 kHz. When the probe was removed, pyOCD failed again.

Thus the fault with the resistor of 330 Ω depends on the load on PC10. The cause is not measured.
A possible cause is a small pulse on PC10 that the capacitance of the probe (some pF) removes. The analyzer cannot show such a pulse, because the probe on PC10 removes the fault.

On the YD board, use a wire as the link.
For a probe PCB, it is not known if a resistor or a wire is better. [Issue #16](https://github.com/OpenMUPP/OpenMUPP/issues/16) tracks this.
A small capacitor from PC10 to GND (10 to 22 pF) can possibly give the same effect as the analyzer probe. The cause above is not confirmed.

The scans of OpenOCD have one TMS value for each shift, so a TMS edge in the middle of an SPI transfer does not occur.
Thus OpenOCD does not find the TMS crosstalk of the 2.2 kΩ link.
Use pyOCD or the raw transfer commands to check a TCK link.

### 18 MHz

The firmware does not use the SPI rate of 18 MHz (`jtag::spiMinShift` is 4).
The STM32F103 test target permits TCK only up to F_CPU / 6 (10.6 MHz at 64 MHz), so 18 MHz cannot be tested with it.
The half period at 18 MHz is 27.8 ns. With the wire, the TMS delay of 4 to 10 ns leaves 17 ns or more for the TMS setup time of the target and the cable delay.
With the resistor of 2.2 kΩ, the delay was up to 32 ns, which leaves no margin at 18 MHz.
TDO must also come back within the half period. Test with a faster target before you lower `jtag::spiMinShift`.
