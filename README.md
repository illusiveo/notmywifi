# notmywifi

Your game is lagging. Is it your Wi-Fi, your ISP or the server? Leave this open while you play and it'll show you where the lag starts.

![notmywifi showing lag on the line to the ISP](docs/demo.svg)

That screenshot is simulated (`notmywifi --demo isp`), so you can see what a bad connection looks like without having one.

## Download

Get `notmywifi.exe` from the [releases page](https://github.com/illusiveo/notmywifi/releases/latest) and run it. It's a single file for 64-bit Windows 10 and 11 and doesn't need admin. It isn't signed, so SmartScreen will probably complain the first time.

Or build it with Rust:

```
cargo install --git https://github.com/illusiveo/notmywifi
```

## Using it

Just run it. Press `s` to save a report you can send to your ISP, `r` to start over and `q` to quit.

```
notmywifi --server example.com     check a server too
notmywifi --once 60                run for 60 seconds, print a report and exit
```

## How it works

Every second it pings your router, your ISP's first router, the internet (Cloudflare and Google, whichever answers first) and your server if you gave it one.

If the internet or the server takes at least 50 ms longer than usual, or doesn't answer, that's lag. Then it looks for the first place on the way that has the same delay. Slow from the router on means it's your side. Router fine but everything after it slow means it's the line to your ISP, and so on.

A slow router on its own doesn't count. Routers answer pings when they feel like it, so if everything behind it is fast, nothing is wrong.

## Things to know

- If someone at home is uploading or downloading a lot, that looks like a problem with your ISP line. Pause it before you call them.
- It looks for spikes compared to your normal ping. If your connection is always slow, that is your normal and it won't complain.
- Lots of game servers ignore pings. It'll say so if yours does.
- With a VPN on, you're testing the VPN.
- IPv4 only.

MIT license.
