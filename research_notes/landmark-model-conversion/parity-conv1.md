| set | n | landmark max abs (crop px) | landmark mean abs | x/y max | x/y Euclid max | z max | presence logit max diff | presence prob max diff | tongue max diff | presence prob (TFLite) min / max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| synthetic | 8 | 0.000519 | 0.000105 | 0.000519 | 0.000574 | 0.000393 | 9.82e-05 | 1.74e-07 | 4.11e-05 | 0.0000 / 0.0018 |
| face | 83 | 0.000329 | 2.28e-05 | 0.000259 | 0.000266 | 0.000329 | 3.91e-05 | 3.23e-10 | 4.02e-06 | 1.0000 / 1.0000 |

| synthetic input | landmark max | landmark mean | presence logit TFLite | ORT | diff | tongue diff |
|---|---:|---:|---:|---:|---:|---:|
| zeros | 0.000519 | 0.000174 | -14.11299 | -14.11309 | 9.82e-05 | 7.66e-07 |
| ones | 0.000343 | 0.000118 | -12.59248 | -12.59241 | 7.06e-05 | 4.17e-07 |
| uniform_seed0 | 0.000511 | 0.000109 | -15.58236 | -15.58235 | 6.68e-06 | 3.29e-14 |
| uniform_seed1 | 0.00029 | 5.19e-05 | -15.17672 | -15.17676 | 3.91e-05 | 4.11e-05 |
| uniform_seed2 | 0.00032 | 8.34e-05 | -14.72540 | -14.72543 | 3.43e-05 | 5.43e-08 |
| uniform_seed3 | 0.000305 | 8.57e-05 | -6.31821 | -6.31811 | 9.68e-05 | 1e-05 |
| uniform_seed4 | 0.000458 | 0.000129 | -7.45033 | -7.45027 | 6.01e-05 | 5.36e-09 |
| gradient | 0.000427 | 8.82e-05 | -8.30144 | -8.30146 | 2.57e-05 | 2.04e-09 |
