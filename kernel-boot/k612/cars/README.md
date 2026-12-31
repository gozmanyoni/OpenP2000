# The cars

One directory for each car this repository builds for. Everything that differs between them at
build time is here; all other files are shared.

| File | What it holds |
| --- | --- |
| `car.conf` | screen size and timing, the camera's area, the start picture |
| `BASE` | SHA-256 of the spike kernel (`zImage-spike`) that this car's build makes. `install/build.sh` stops at another one; change it deliberately |
| `p2000-openmmi.conf` | defaults of the settings: driving side, knob or touch. In the root image as `/etc/p2000-openmmi.conf` |
| `car-settings.conf` | the camera settings sent to the MCU at every start. In the root image as `/etc/openp2000/car-settings.conf` |

`car.conf` is packed into the kernel as it is, so even a changed comment gives another `BASE`. That is why its
comment still calls `make-car-header.sh` by its old name, `car-h.sh`.

`CAR` names the directory, for every build script: `CAR=cic sh release/build-release.sh`. Without it
the car is `cic`.

- **Device trees and the camera driver** get the values as `car.h`, made by `make-car-header.sh`.
- **The start scripts** in the initramfs read `car.conf` itself, `/lib/p2000/car.conf` there. Without
  that file they take the CIC's values.
- **The interface** knows the car by its profile (`livi-core-proto/src/car.rs`). The profile has the
  directory's name and is written to `/etc/openp2000/car-profile`.

The boot loader does not check which car an image is for.
