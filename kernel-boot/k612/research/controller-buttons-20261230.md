# Answer or end a call, and the controller's buttons (2026-12-30)

State: patch 0567 and build 07 of openp2000-mcu. Both **ran on the car** on 2026-12-30: the boot loader took
the longer file, the MCU reported build 7, minor number 3, and a button of the *steering wheel* was chosen and
changed the page at each of 9 presses (log). Later that day a real call was answered and ended with a chosen
button (owner's report, no log). **Not tried there:** a button of the controller. From issue 42 (end a call with the wheel's phone button).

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

## A press that reached the radio (patch 0569)

On the car on 2026-12-30, once (owner's report, no log): recirculate, chosen for "Next telemetry page", was
pressed just after going from CarPlay to OpenP2000's own pages, and the CIC's picture came up.

- Likely cause, from the code: a button was held back only while it had something to do, so a page's
  not without the gauges, which are away while the pages change. The radio then got the press.
- A second gap: the MCU takes new rules only after the old ones are let go (`16/C3` with 0). The list
  changed each time the gauges came or went, and all buttons were free for a moment.
- Now all buttons with an action are held back all the time. The list changes only with the settings
  and while a button is being chosen. A press without a use does nothing here. The MCU still holds
  them only while our picture is up, so on the CIC's own picture the CIC gets all of them; the wheel's
  also still act here then.
- On the car the same day, in test image 0.14.1-alpha.fix1: the buttons worked well (owner's report, no log;
  which presses were tried is not noted).

## Flash

Build 07 is 1799 bytes and needs one 2 KB page more than the vendor's application. It ends at
`0x08019078`; the chip's flash (GD32F105RBT6, 128 KB) ends at `0x08020000`. `patch.py` checks
both the end and the number of pages. The boot loader of one unit took it (2026-12-30).

## CarPlay's home screen and its apps (2027-01-01)

State: in test image `buttons1` on the car (2027-01-01, MCU build 07): the owner mapped NAV and TEL to CarPlay actions
and reports that it worked well. CarPlay home, Music app and Android Auto: tests and simulator only. Asked for in issue 42. New actions: "CarPlay home", "Maps app",
"Phone app", "Music app"; eight buttons instead of four (the MCU and its tool take eight rules).

| Action | CarPlay | Android Auto |
| --- | --- | --- |
| CarPlay home | the knob's Home key (HID "AC Home"), pressed and let go | key Home |
| Maps app | `requestUI` with `maps:` | key Navigation |
| Phone app | `requestUI` with `mobilephone:` | key Tel |
| Music app | `requestUI` with `music:` (Apple Music) | key Media |

What is known to work:

- **Home key:** seen on the car on 2026-12-07. Core sent it each time CarPlay was opened from our Home, and the phone
  went to its home screen (`reverse-camera.md`); it has been off on the P2000 since.
- **The three names** are in LIVI's own table of pages (`livi-core-proto/src/api_doc.rs`, `/projection/<app>`).
  LIVI's code sends them like this. No log or note here shows one of them on a phone.
- **Android Auto:** the keys are in LIVI's code. Which of them a phone follows was not tried.

What they do besides:

- The phone's picture comes to the front first, in core, in one step. Otherwise LIVI's "home screen when shown"
  could come after the app and replace it.
- Nothing without CarPlay or Android Auto (also with AirPlay only), over a question on the screen, in reverse, and
  while a call rings, as it is not known what the phone would do with the call. During a call they work, and the
  phone's picture then stays when the call ends.

### NAV, TEL, CD and RADIO beside the knob

| MCU | On OpenP2000's picture |
| --- | --- |
| original, or a build before 07 | a short press shows the CIC's picture; Linux hears nothing, so the button cannot be chosen |
| build 07 and later | a chosen button is held back: no switch to the CIC, and OpenP2000 does its action |

- On the CIC's own picture they always stay the CIC's: the MCU then neither holds them back nor tells Linux. So
  NAV there opens the CIC's navigation, not CarPlay's maps.
- The MCU can hold bits 04 to 80 of byte 5. Menu (01) and Back (02) cannot be chosen.
- NAV and TEL can be learned (owner, on the car, 2027-01-01). RADIO was not reported. If a button cannot be heard,
  its page says "None heard".
- No new MCU build is needed for this. One would be needed for NAV to lead from the CIC's picture to CarPlay.
