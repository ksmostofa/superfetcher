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

The drivers are `bench/idm.py` and `bench/fdm.py`. If you know a fairer way to
run them, please tell us.

## Not tested, and why

* **Motrix** downloads with aria2, which is tested.
* **XDM**, **AB Download Manager** and **JDownloader** have no command line that
  downloads one file and reports back.
