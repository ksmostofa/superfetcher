# The download benchmark

What this answers: **if you use this downloader every day, how long do you wait,
do you get the right file, what does it cost you, and does it get in the way?**

The rules below were written and saved before the first run. A change to the
rules gets a new version number, and results of different versions are never
mixed. This is version 1.

It was written by the authors of Superfetcher, one of the tools tested. That is
a conflict of interest, so: the rules are fixed first, the scores are absolute
and not "compared with us", every raw result is published, and results we lose
are published in the same table. Anyone can rerun it on GitHub's computers.

## The four scores

Each score runs from 0 to 100 and means something by itself.

| Score | Meaning |
|---|---|
| **Speed** | How close to the line's limit. 100 = the file could not have come any faster. A wrong or unfinished file scores 0. |
| **Reliability** | How often you end up with the right file when something goes wrong. |
| **Data** | Share of the data sent that was useful. 80 = a fifth was paid for twice. |
| **Manners** | While it downloads, how much of a video call on the same line arrives on time. |

**Overall** is the plain average of the four. No weights to argue about.

Because 100 is the physical limit, no tool can score ten times another good
tool. Where a tool really is many times faster, the seconds show it.

Computer time and memory are measured and shown but not scored.

## Speed: eight lines, two files each

| Line | Speed | Round trip | Loss |
|---|---|---|---|
| Fibre | 500 Mbit/s | 10 ms | none |
| Cable | 100 Mbit/s | 25 ms | none |
| Slow DSL | 6 Mbit/s | 35 ms | none |
| Phone, 4G | 25 Mbit/s | 60 ms, uneven | 0.3% |
| Busy café Wi-Fi | 10 Mbit/s | 50 ms, uneven | 2% |
| Satellite, low orbit | 100 Mbit/s | 45 ms, uneven | 0.5% |
| Satellite, high orbit | 40 Mbit/s | 600 ms | none |
| Another continent | 100 Mbit/s | 220 ms | 0.1% |

* The files are **a document** (2 MB) and **an app**: ten seconds of that line.
* Every line has room for 50 ms of waiting data, like a decent home router.
* Two servers on the cable line behave as file hosts do: one gives each
  connection 1 MB/s, one refuses more than four connections.
* The limit is: file size divided by line speed, after 3 round trips to start.
  4.4% of the line goes to the addresses on every packet, so that is taken off.
  For the slow host the limit is the same: a tool may open more connections.
* After 150 seconds a run is stopped and counts as failed.
* Both ends use the "cubic" traffic control that most computers use.

## Reliability: ten everyday troubles

A local server acts them out. Where a person would run the command again, it is
run again, up to five times. A wrong file that is called a success is a failure,
and it is counted separately, because it is worse than an error message.

1. Nothing goes wrong
2. The computer loses power halfway
3. Wi-Fi drops out for 6 seconds
4. The server hangs up every 1.5 MB
5. One connection goes quiet and stays quiet
6. The server refuses more than 3 connections
7. The server cannot resume
8. The file is replaced while downloading
9. An older file with the same name is already there
10. The file arrives damaged, and a checksum is published beside it

## Data

Bytes sent by the server divided by the size of the file, over all speed runs
and every trouble that ended with the right file.

## Manners

On the cable line, a stream of 4 Mbit/s runs beside the app download, one piece
every 20 ms, as a video call sends them. The score is the share of pieces that
arrive within 150 ms. Above that delay, people start to talk over each other
(ITU-T G.114).

## Fair play

* Each tool gets the options its own manual gives for fast, reliable downloads.
  All commands are in `bench/tools.py`.
* Tools take turns in a different order each round. Five rounds or more.
* The table shows the middle result, and every single result is in the raw file.
* Two tools whose middle results differ by less than 3% are called equal.
* Apps with a window are started first, and only the download is timed.
* Every tool starts with an empty home folder. Superfetcher forgets what it has
  learned, so it cannot win by remembering the test.

## MDM and Aria2 Next

Added on 23 December 2026. The rules and the scores did not change.

* **Mister Download Manager 0.6.1** runs with its own command line and 16
  connections. That looks only twice a second whether the download is over, so
  its clock stops when the file gets its final name, not when the command ends.
  After a crash it goes on only when told to, with the state file it left.
* **Aria2 Next 3.1.5**, the engine of Rayburst (once Motrix Next), gets the same
  options as aria2.

## IDM and FDM

Added on 23 December 2026, after the first runs. The rules and the scores did
not change. Neither has a command line made for this, so this is how they run:

* **Internet Download Manager 6.43** is a Windows program. It runs here in Wine
  11.23, with the command its manual gives. It gets 16 connections, like aria2
  and axel: that was faster than its own 8 and no slower than 32. Its clock
  starts at its first connection. Wine may cost it something, so read its
  result as "IDM on Linux".
* **Free Download Manager 6.37** gets the link from the helper program that its
  own browser extension uses. "Ask me about each download" is off.
* Both wait for ever on a computer that has no way to the internet, and the
  simulated lines have none. In their turns they are shown a way that leads
  nowhere.

Until the next official run has them, here is a race on a laptop: three rounds,
raw results in `bench/laptop-idm-fdm.json`. It has fewer rounds than the rules
ask for and another computer, so do not compare it with the official table.

**Seconds for an app (ten seconds of the line)**

| Line | Limit | Superfetcher | IDM | FDM |
|---|---:|---:|---:|---:|
| Phone, 4G | 10.64 | **11.05** | 11.42 | 11.74 |
| Cable | 10.53 | **10.60** | 11.42 | 11.01 |
| Fibre | 10.49 | **10.56** | 11.30 | 11.57 |
| Slow DSL | 10.56 | **10.79** | **10.73** | **10.75** |
| Host with 4 connections at most | 10.53 | **10.68** | 11.02 | 11.03 |
| Busy cafe Wi-Fi | 10.61 | **11.49** | 12.26 | **11.41** |
| Another continent | 11.12 | **14.03** | 18.58 | 18.66 |
| Satellite, high orbit | 12.26 | **18.72** | 25.50 | 29.39 |
| Satellite, low orbit | 10.59 | **12.38** | 18.93 | 18.50 |
| Host with 1 MB/s per connection | 10.53 | **10.92** | 12.64 | 11.29 |

**Seconds for a document (2 MB)**

| Line | Limit | Superfetcher | IDM | FDM |
|---|---:|---:|---:|---:|
| Phone, 4G | 0.85 | **1.27** | 1.34 | 1.51 |
| Cable | 0.24 | **0.31** | 0.41 | 0.51 |
| Fibre | 0.06 | **0.12** | 0.17 | 0.20 |
| Slow DSL | 2.89 | **2.96** | **3.02** | 3.06 |
| Host with 4 connections at most | 0.24 | 0.44 | **0.41** | **0.42** |
| Busy cafe Wi-Fi | 1.82 | **2.55** | **2.61** | 3.00 |
| Another continent | 0.83 | **1.62** | 3.16 | 3.11 |
| Satellite, high orbit | 2.22 | **4.23** | 7.29 | 8.46 |
| Satellite, low orbit | 0.30 | **0.85** | **0.86** | 1.02 |
| Host with 1 MB/s per connection | 0.24 | **0.51** | 0.76 | 0.62 |

The drivers are `bench/idm.py` and `bench/fdm.py`. If you know a fairer way to
run them, please tell us.

## Not tested, and why

* **Motrix** downloads with aria2, which is tested.
* **XDM**, **AB Download Manager** and **JDownloader** have no command line that
  downloads one file and reports back.
