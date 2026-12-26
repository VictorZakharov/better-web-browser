# Web Bluetooth and WebUSB

Secure top-level documents can use Bluetooth Low Energy devices through `navigator.bluetooth`,
following [Web Bluetooth](https://webbluetoothcg.github.io/web-bluetooth/), and USB devices through
`navigator.usb`, following [WebUSB](https://wicg.github.io/webusb/).

## Who decides what

A page gets no device until the user has chosen it in Breeze's own window, which names the site that
asks. The renderer checks and converts the page's options and never touches a device. The browser
process does everything that a site is trusted for:

- It takes the origin from its own record of the document and refuses embedded documents.
- `requestDevice()` needs a user action, and a visible window in front that shows the page. There is
  one such window at a time. Bluetooth scanning runs only while it is open.
- It gives the page a number for the device. Another origin cannot use that number, and the
  Bluetooth identifier that a page sees differs for every origin.
- A permission lasts until the browser closes, and is never stored. For a USB device without a
  serial number it ends when the device is unplugged, because nothing tells such a device from
  another of its kind.
- Bluetooth services have to be named when the page asks for the device.
- The attributes, manufacturer data and USB devices on the public
  [Web Bluetooth](https://github.com/WebBluetoothCG/registries) and
  [WebUSB](https://github.com/WICG/webusb/blob/main/blocklist.txt) blocklists are refused, for
  example those of keyboards and security keys. So are USB interfaces of the classes that WebUSB
  protects: audio, HID, mass storage, smart card, video, audio/video and wireless controllers.

Each document's use of a device has its own thread in the browser process. Leaving the page or
closing the tab or window ends the connection and closes the window for choosing.

## Windows

Bluetooth goes through the Windows Runtime, which also keeps pairings. USB goes through WinUSB, by
way of the `nusb` crate, so a page can describe any device but can open only the interfaces that
Windows gave the WinUSB driver. Devices made for WebUSB ask for that driver themselves.

## Not implemented

- Isochronous USB transfers report `NotSupportedError`.
- WinUSB cannot reset a device or change its configuration; both report `NetworkError`, except for
  selecting the configuration that is already in use.
- A single USB transfer moves at most 4 MiB.
- `watchAdvertisements()`, filters on service data, and included services.
- Permissions that outlive the browser, and delegation to embedded documents.

## Checks

Automated tests cover option checking, both interfaces from script to browser with the test playing
the device, filters, blocklists, permissions, message bounds, delivery when a device talks faster
than the page listens, and the chooser's contents in a window that is never shown. They ask Windows
which USB devices are connected but open none. Talking to a real device is a manual check, for
example with the [Web Bluetooth samples](https://googlechrome.github.io/samples/web-bluetooth/).
