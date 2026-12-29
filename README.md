# SwiftRoute

**Your AI agent can now route your circuit boards.** You place the parts in KiCad. Your agent runs SwiftRoute, which draws the tracks, checks them, and tells the agent what is left to fix.

No window to click in, nothing to subscribe to, and one small program that runs on your own computer.

![SwiftRoute next to four open-source routers on 13 popular boards: 7 routed cleanly against 3 for the next best, 99% of connections made, the smallest program, the least memory and the fewest vias. Track length is where the others do better.](docs/img/table.png)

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

![The same board routed twice. Told which track is sensitive, SwiftRoute brings its calculated noise from 132 mV down to 2.4 mV, and failed electrical checks on six test boards from 18% to 1%.](docs/img/electrical.png)

## Who it is for

SwiftRoute is made to give **individuals and small organisations** more power: makers, students, freelancers, startups, associations and small businesses. Good board design shouldn't need a large team or an expensive program.

## License

SwiftRoute is free to use, change and share, for paid work too. The [license](LICENSE) covers everything except work for large companies.

A company is large if it has **50 or more people, or 10 million USD or more in yearly revenue**, counted together with its parent and sister companies. Using SwiftRoute there, or for a job that one ordered from you, takes a separate license. Selling your own product to a large company doesn't.

This makes SwiftRoute source-available rather than open source. The files that work with KiCad's Python module are under the [GPL](LICENSE-GPL-3.0.txt) instead, as KiCad is; each says so at its top. **For a separate license:** the contact address is not set yet.

## Good to know

- **It is young.** One person makes it, and no board routed with it has been manufactured yet. Look the result over before you order.
- **It doesn't finish every board.** Dense boards can end with a few connections open. Your agent can often close them; that is what the tool is built for.
- **The numbers above are the developer's own.** SwiftRoute was improved on those boards while testing, and the electrical figures are calculated, not measured. [How it was tested](docs/BENCHMARK.md).

## Read more

- [Technical overview](docs/OVERVIEW.md): how it works, results in detail, and all documentation
- [Install](docs/INSTALL.md) and [a first board in ten minutes](docs/TUTORIAL.md)
- [The best result on a real board](docs/GUIDE.md), step by step
- [What changed](CHANGELOG.md), and [what it builds on](THIRD_PARTY.md)
