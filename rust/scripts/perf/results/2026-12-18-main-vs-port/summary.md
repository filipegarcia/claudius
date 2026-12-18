**Start-up** (ms to the first `/api/workspaces` answer; median of every cold start)

| backend | median ms | runs | all runs |
| --- | --- | --- | --- |
| ts | 2568 | 7 | 3402, 1708, 2568, 3803, 1770, 2219, 3029 |
| rust | 153 | 7 | 579, 65, 153, 190, 81, 50, 157 |

**Requests, one at a time** (ms; p50 and p95 are the mean of the rounds, first is round 1's first call; CPU ms is the server's CPU per timed call, mean of the rounds)

| request | response | ts p50 | ts p95 | ts first | ts CPU ms | rust p50 | rust p95 | rust first | rust CPU ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| workspaces | 0.4 KB | 3.8 | 14.1 | 10.6 | 3.92 | 1.3 | 4 | 2.9 | 0.27 |
| session list (32) | 19.8 KB | 54.1 | 133.2 | 72.8 | 26 | 46.9 | 101.3 | 231.8 | 14.3 |
| transcript, median (1.7 MB) | 725.4 KB | 144.3 | 421.4 | 91.4 | 60.5 | 15.5 | 180.6 | 52.9 | 11.75 |
| transcript page of 50, median | 95.8 KB | 43.3 | 179.6 | 29.8 | 23.17 | 2.7 | 54.3 | 6.4 | 1.5 |
| transcript page of 50, largest (107 MB) | 88.6 KB | 100.6 | 190.3 | 109.7 | 52 | 2.3 | 5.4 | 148.2 | 1.5 |
| transcript, largest (107 MB) | 44.63 MB | 4108.2 | 7488.6 | 4734.7 | 3357 | 786.4 | 1230 | 1154.4 | 797 |
| search all sessions | 3.2 KB | 1404.4 | 2156.1 | 1678.4 | 778.5 | 130.8 | 197.7 | 341 | 285.5 |
| git status | 0.1 KB | 381.1 | 902.9 | 1200.7 | 12.17 | 282.1 | 709.1 | 927.4 | 5.17 |
| files, repo root | 3.8 KB | 9 | 63.7 | 121.5 | 6.9 | 1.7 | 15.7 | 3 | 0.75 |
| files, name search | 21.0 KB | 325.8 | 789.4 | 264.3 | 132.25 | 52.9 | 113.9 | 44.4 | 42.75 |
| cost overview | 7.0 KB | 83.5 | 140.8 | 4869.7 | 53.5 | 4.5 | 12.3 | 236.3 | 4 |

**Requests, many at once** (5 s of back-to-back requests from c clients; mean of the rounds; CPU ms is the server's CPU per request answered)

| request | clients | ts req/s | ts p50 ms | ts p95 ms | ts CPU ms | rust req/s | rust p50 ms | rust p95 ms | rust CPU ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| workspaces | 32 | 298 | 179.8 | 398.1 | 2.35 | 3222 | 5.1 | 31.1 | 0.19 |
| session list | 8 | 25 | 468 | 928.8 | 27.04 | 95 | 62.5 | 223.9 | 13.34 |
| files, repo root | 16 | 325 | 46.3 | 108.9 | 3.41 | 3198 | 2.5 | 22.2 | 0.6 |

**Memory and CPU over the bench** (MiB of the server's process tree; mean of the rounds)

| backend | RSS at start | RSS after | peak RSS | CPU s (bench) | CPU s (15 s idle) | processes |
| --- | --- | --- | --- | --- | --- | --- |
| ts | 164.2 | 528.4 | 1811.1 | 55.8 | 0.09 | 1 |
| rust | 16.7 | 99.3 | 464.6 | 30.7 | 0.02 | 1 |

**Memory per step** (phase probe, one fresh server each; MiB held 1.5 s after the step, and the step's peak; footprint is macOS's phys_footprint 1.5 s after the step)

| step | ts after | ts peak | ts footprint | rust after | rust peak | rust footprint |
| --- | --- | --- | --- | --- | --- | --- |
| idle | 173 | 173 | 132 | 21 | 22 | 10 |
| session list ×10 | 183 | 183 | 130 | 23 | 23 | 11 |
| every transcript once (32) | 510 | 677 | 440 | 29 | 397 | 18 |
| 107 MB transcript ×3 | 627 | 724 | 547 | 29 | 446 | 18 |
| 107 MB page of 50 ×3 | 488 | 627 | 408 | 23 | 162 | 16 |
| search ×3 | 974 | 1400 | 897 | 25 | 27 | 18 |
| session list, 8 at once for 3 s | 474 | 983 | 394 | 43 | 43 | 34 |
| 107 MB transcript, 4 at once | 1305 | 1366 | 1214 | 63 | 1492 | 55 |
| cost overview ×3 | 1306 | 1317 | 1215 | 75 | 129 | 66 |

**Held after the sequence** (MiB, *s* seconds after the last step ended; the peaks are over the whole probe, footprint's from phys_footprint_peak)

| backend | RSS +5 s | footprint +5 s | RSS +30 s | footprint +30 s | peak RSS | peak footprint |
| --- | --- | --- | --- | --- | --- | --- |
| ts | 1257 | 1236 | 668 | 613 | 1400 | 1359 |
| rust | 75 | 65 | 54 | 44 | 1492 | 1578 |

**A tiny request while two clients load the largest transcript** (`/api/workspaces`, ms)

| backend | when | n | p50 | p95 | p99 | max | over 100 ms | heavy loads done |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| ts | quiet, 4 s | 1957 | 1.8 | 3.2 | 5.4 | 60.9 | 0 |  |
| ts | loaded, 12 s | 925 | 3.4 | 35.9 | 100.2 | 1073.6 | 10 | 4 |
| rust | quiet, 4 s | 12583 | 0.2 | 0.5 | 1.5 | 21.2 | 0 |  |
| rust | loaded, 12 s | 19341 | 0.3 | 1.5 | 7.6 | 175.8 | 3 | 31 |

**Paired A/B** (2 runs, load average 42.2-49.6; medians over the runs; "ts" is the base; a ratio is the median of the per-call (or per-window) ratios: under 0% is faster for ms, over 0% for req/s)

| request | ts p50 ms | rust p50 ms | rust / ts | per run |
| --- | --- | --- | --- | --- |
| workspaces | 2 | 0.5 | -75.8% | -79.9%, -71.8% |
| session list (32) | 31.9 | 32 | +0.8% | +0.9%, +0.6% |
| transcript, median (1.7 MB) | 48.1 | 14.3 | -70.7% | -71.2%, -70.3% |
| transcript page of 50, median | 17 | 2 | -87.4% | -88.1%, -86.7% |
| transcript page of 50, largest (107 MB) | 46 | 1.8 | -95.4% | -96%, -94.8% |
| transcript, largest (107 MB) | 3111.9 | 830.5 | -73.8% | -73.4%, -74.2% |
| search all sessions | 1013.3 | 143.5 | -84.8% | -82.2%, -87.5% |
| git status | 154.2 | 138.1 | -2.8% | -2.7%, -2.9% |
| files, repo root | 4.3 | 1 | -76.8% | -77.8%, -75.8% |
| files, name search | 69.3 | 33.3 | -50.8% | -50%, -51.6% |
| cost overview | 36.1 | 4.4 | -87.7% | -87.7%, -87.8% |
| workspaces, 32 at once (req/s) | 995 | 6015 | +570.9% | +514.8%, +627% |
| session list, 8 at once (req/s) | 47 | 144 | +242.5% | +300.8%, +184.1% |
| files, repo root, 16 at once (req/s) | 377 | 4778 | +1181.1% | +1016.3%, +1346% |
