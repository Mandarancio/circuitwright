# What is in these files

The programs here are built by `../stm32.sh` from `../stm32*.c`, which have the
licence of Circuitwright, with code of STMicroelectronics and Arm:

- ST's drivers, `stm32f0xx_hal_driver` and those of the F1, F4, G0, G4, H7,
  L0 and L4: BSD-3-Clause, below
- `cmsis_device_f0`, `_f1`, `_f4`, `_g0`, `_g4`, `_h7`, `_l0`, `_l4` of ST and the CMSIS of Arm:
  Apache License 2.0, https://www.apache.org/licenses/LICENSE-2.0

The pins in `crates/cw-cosim/src/stm32.txt` are from ST's `STM32_open_pin_data`,
which is BSD-3-Clause as well.

## BSD-3-Clause

Copyright 2016 (F0, F1, L0), 2017 (F4, H7, L4), 2018 (G0), 2019 (G4), 2020 (pins) STMicroelectronics.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.
3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS
OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE,
EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
