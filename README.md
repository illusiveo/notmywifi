# notmywifi

**Is the lag your Wi-Fi, your ISP or the server?** Leave this running while you play or take a call. It shows where the lag starts and keeps a log you can send to your ISP.

![notmywifi blaming the line to the ISP, using simulated data](docs/demo.svg)

- One small `.exe`: nothing to install, no admin rights
- Written in Rust with zero dependencies
- No account and no telemetry. It only sends pings

## Get it

Download `notmywifi.exe` from [Releases](https://github.com/illusiveo/notmywifi/releases/latest) and run it. Windows 10 or 11, 64-bit.

The file isn't code-signed, so Windows may show a SmartScreen warning. If you'd rather build it yourself, install [Rust](https://rustup.rs) and run:

```
cargo install --git https://github.com/illusiveo/notmywifi
```

## Use it

```
notmywifi                          watch your connection live
notmywifi --server example.com     also measure a server
notmywifi --once 60                check for 60 seconds, print a report, exit
notmywifi --demo wifi              see what a problem looks like (wifi, isp, server)
```

While it runs, `s` saves a report, `r` starts over and `q` quits.

## How it decides

Once a second it pings four places at the same moment: your router, your ISP's first router, the internet (Cloudflare and Google, whichever answers faster) and your server, if you gave one.

A check counts as lag when the internet or your server takes at least 50 ms longer than usual, or doesn't answer. The blame goes to the first place that shows the same delay:

| Router | ISP | Internet | Server | Verdict |
|:---:|:---:|:---:|:---:|---|
| slow | slow | slow | slow | Your Wi-Fi, cable or router |
| ok | slow | slow | slow | The line to your ISP |
| ok | ok | slow | slow | Further out, past your ISP's first router |
| ok | ok | ok | slow | The server |
| slow | ok | ok | ok | Nothing. Your router was just slow to answer a ping |

The last row matters. Routers often put pings last, so a tool that only looks at each hop alone will report problems that aren't there.

## Limits

- "The line to your ISP" can also mean your own line is full. Pause big uploads and downloads before you call them.
- It compares with your usual ping, so it finds spikes and drops. A connection that is always slow looks normal to it.
- Many game servers ignore pings. notmywifi tells you when that happens and won't guess.
- With a VPN on, it measures the path through the VPN.
- IPv4 only.

## License

[MIT](LICENSE)
