![SwiftRoute: a small circuit-board router made for AI agents](docs/img/banner.png)

**Your AI agent can now route your circuit boards.** You place the parts in KiCad. Your agent runs SwiftRoute, which draws the tracks, checks them, and tells the agent what is left to fix.

No window to click in, nothing to subscribe to, and one small program that runs on your own computer.

| 13 popular boards | SwiftRoute | fastroute | Freerouting | KiCadRoutingTools | trouting |
|:--|:-:|:-:|:-:|:-:|:-:|
| Clean boards | **7** | 1 | 0 | 2 | 3 |
| Connections made | **99.0%** | 91.3% | 91.2% | 12.5% | 22.6% |
| Program size | **2.6 MB** | 4.7 MB | 165 MB | 161 MB | 147 MB |
| Peak memory ¹ | **169 MB** | 2,304 MB | 1,486 MB | 832 MB | 1,901 MB |
| Run time ¹ | **58 s** | 78 s | 160 s | 160 s | 863 s |
| Vias ¹ | **135** | 199 | 238 | 455 | 398 |
| Track length ¹ | 10.9 m | 10.6 m | 10.5 m | 10.3 m | **9.6 m** |

<sub>**Bold** is best. ¹ On the two boards that all five connected in full. A run without a result counts as nothing connected. [Numbers and limits](#good-to-know).</sub>

## Get it working with your agent

You don't need to learn SwiftRoute. Your agent does.

**1. Give this to your agent** (Claude Code, Codex, Cursor, or any agent that can run commands):

```
Install SwiftRoute from https://github.com/NoraS022/swiftroute by following docs/INSTALL.md.
Then read skills/swiftroute/SKILL.md, and route the example board to see that it works.
```

You need Linux, [Rust](https://rustup.rs), and KiCad if your boards are made there. Other systems are untested. In Claude Code you can also add it as a plugin: `/plugin marketplace add NoraS022/swiftroute`, then `/plugin install swiftroute@swiftroute`.

**2. Ask in plain words.**

> Route board.kicad_pcb. Work on a copy, and show me a picture when it's done.

> The motor outputs carry 5 A, and the current sensing must stay quiet. Route it with that in mind.

> Three connections are still open. Look at why, and finish them.

**3. Look at the result in KiCad.** The agent hands back an ordinary board file, checked with KiCad's own rules.

You don't use KiCad? SwiftRoute also reads Specctra DSN, which many PCB programs can write.

## It knows which tracks matter

Tell your agent which tracks carry power, make noise or measure something small. SwiftRoute makes power tracks wide enough, keeps noise away from the sensitive ones, and works out widths for 50 ohm and USB.

![The same board routed twice. Not told which track is sensitive: 132 mV of noise. Told: 2.4 mV.](docs/img/noise.png)

<sub>Light blue: a track that measures motor current and stands 8 mV of noise. Red: the noisy motor tracks.</sub>

On six test boards, that takes failed electrical checks from 18% to **1%**. The other four routers got the board only, with nothing set by hand, and end at 19 to 27%.

| What it does for you | SwiftRoute | fastroute | Freerouting | KiCadRoutingTools | trouting |
|:--|:-:|:-:|:-:|:-:|:-:|
| Quiet sensitive tracks | ✅ | by hand | by hand | by hand | by hand |
| Wide power tracks | ✅ | by hand | by hand | by hand | by hand |
| Ground path for signals | ✅ | – | – | ✅ | – |
| Checks noise and heat | ✅ | – | – | partly | – |
| USB and other pairs | ✅ | ✅ | – | ✅ | – |
| Widths for 50 ohm | ✅ | ✅ | by hand | ✅ | by hand |

## Who it is for

SwiftRoute is made to give **individuals and small organisations** more power: makers, students, freelancers, startups, associations and small businesses. Good board design shouldn't need a large team or an expensive program.

## License

SwiftRoute is free to use, change and share, for paid work too. The [license](LICENSE) covers everything except work for large companies.

A company is large if it has **50 or more people, or 10 million USD or more in yearly revenue**, counted together with its parent and sister companies. Using SwiftRoute there, or for a job that one ordered from you, takes a separate license. Selling your own product to a large company doesn't.

This makes SwiftRoute source-available rather than open source. The files that work with KiCad's Python module are under the [GPL](LICENSE-GPL-3.0.txt) instead, as KiCad is; each says so at its top. **For a separate license**, contact [@noras022 on X](https://x.com/noras022).

## Good to know

- **It is young.** One person makes it, and no board routed with it has been manufactured yet. Look the result over before you order.
- **It doesn't finish every board.** Dense boards can end with a few connections open. Your agent can often close them; that is what the tool is built for.
- **The numbers above are the developer's own**, from December 2026. SwiftRoute was improved on those boards while testing; the others were not. fastroute and Freerouting read DSN files, which can't carry KiCad's hole rule, and that explains many of their errors. Program size leaves out KiCad and Python. The electrical figures are calculated, not measured. [How it was tested](docs/BENCHMARK.md).

## Read more

- [Technical overview](docs/OVERVIEW.md): how it works, results in detail, and all documentation
- [Install](docs/INSTALL.md) and [a first board in ten minutes](docs/TUTORIAL.md)
- [The best result on a real board](docs/GUIDE.md), step by step
- [What changed](CHANGELOG.md), and [what it builds on](THIRD_PARTY.md)
