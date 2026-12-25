# Portability: it must work on any Windows PC

ACECM ships as one `ACECM.exe`. The test for every change: **download the
release exe onto a PC that has Steam, the game and a dedicated server, and
nothing else from this repo.** If it only works on the PC it was made on, it
is not done.

## Rules

1. **No machine paths in source or defaults.** Not a user's folder, not one
   particular server exe name. The path defaults stay empty: detect
   (`native/src/detect.rs`: Steam libraries and generic names), then Settings.
2. **User data is `%LOCALAPPDATA%\ACECM`.** Never write next to the exe. Set
   `ACECM_DATA` to an empty folder for a clean test.
3. **Everything ACECM needs is inside the exe** (`native/build.rs` packs the
   UI, the catalogs, the converter and evoview). Helper jobs are
   `ACECM.exe --tool <name>`; there is no Python on a user's PC.
4. **Protobuf schemas and TLS keys are made on that PC**, from its own game.
   Never ship keys, `.desc` files or anything of Kunos'.

## Things that worked here and broke elsewhere

| What we did | What happened |
|---|---|
| Defaulted to a renamed server exe | A stock install has `AssettoCorsaEVOServer.exe`: "exe not found" |
| `CREATE_NO_WINDOW`, or no stdout, for the server | It prints `Start Server`, then dies (`0xC0000409`) |
| Sent the server's stdout to a log and closed the log | The same death |
| In-game year outside 2020-2035 | The same death, before the port opens |
| Needed `cars.json` / `events_*.json` next to the server | A stock server has neither: use the copies in the exe |
| Trusted a saved process id | Windows had given it to another program |
| Took a dead inspector for a closed game | The game's window stayed up |
| Listed cars and tracks from the stock files only | New mods never appeared in Drive |

The dedicated server is a console program: give it `CREATE_NEW_CONSOLE`
(hidden is fine) and a log file ACECM keeps open until it exits.

Steam drops launch arguments, so the lobby address is written into the game's
exe. Where Steam sits under Program Files, the first write may need **Run as
administrator** once.

## Before a change is done

- [ ] No new absolute path, user name or one-off exe name.
- [ ] It works with an empty `ACECM_DATA` folder and the built exe.
- [ ] Missing server catalogs, a left-over process id and a dead inspector do
      not fool it.
- [ ] `config.json` and `data/` are not in the commit.
