# Answer or end a call, and the controller's buttons (2026-12-30)

State: patch 0567 and build 07 of openp2000-mcu. Both **ran on the car** on 2026-12-30: the boot loader took
the longer file, the MCU reported build 7, minor number 3, and a button of the *steering wheel* was chosen and
changed the page at each of 9 presses (log). **Not tried there:** a button of the controller, and a call. From issue 42 (end a call with the wheel's phone button).

## What cars do

One BMW Bluetooth phone manual (10/05: X3, X5, Z4, E46) gives one control on the wheel for accepting a
call, dialling an entry of the phone book and ending a call. That it is the phone button is inferred
from it. What a long press or a second call does there was not found.

## Answer or end call

One action, because the wheel has one button:

| Call | The button sends |
| --- | --- |
| rings (also a second one beside a call) | CarPlay: hook switch. Android Auto: key "call" |
| goes on | CarPlay: drop. Android Auto: key "end call" |
| none | nothing, so that no number is dialled by accident |

Core decides, as it knows the call. What it goes by:

- CarPlay: the phone's own call state (iAP2), else whether the call's audio is up.
- Android Auto: its list of calls, else whether the Bluetooth call audio is up.

**Open:** the car logs kept here have only "CarPlay call Ended", never Ringing or Active. Whether there
was a call in any of them is not known. If the phone does not say that a call rings, the button cannot
answer it; ending still works by the audio. Each press writes `[core] call button:` with
what core knew, so one log of a real call settles it.

The vendor's MCU application gives Linux no key for the phone button, so this needs the MCU extension
(build 05 or later) for the wheel.

## The controller's buttons

- With the vendor's MCU application a short press of any button but Back shows the original radio's
  picture, and Linux is told nothing.
- Build 07 holds chosen ones back (rules for `267`, minor number 3) and passes presses on while our
  picture is up. Menu, Back, the knob and its tilts cannot be held.
- An older build would drop a whole list of rules that has one for `267`. So the UI offers the
  controller only from minor number 3 on, and says "needs a newer MCU" beside a button chosen before.
- A press is not compared with a message at rest: the MCU passes presses only. The same message said
  again (the car repeats it, the MCU too) is not a second press.
- Which bit is which button is not known for sure, so they are named "Controller button 08" and so on.

**Older blue unit:** as its owner describes it, it is wired at the controller and not at the head unit's
plug. Wheel buttons then reach the radio whatever the MCU does, while the controller's pass through the
unit, as the knob does. The controller's buttons should work there. Not tried; the bus a controller is
on there is assumed to be bus 0.

## Flash

Build 07 is 1799 bytes and needs one 2 KB page more than the vendor's application. It ends at
`0x08019078`; the chip's flash (GD32F105RBT6, 128 KB) ends at `0x08020000`. `patch.py` checks
both the end and the number of pages. The boot loader of one unit took it (2026-12-30).
