# Host

The Jade host and its command line, in Rust. `jade serve` runs the host, and `jade --help` names the other commands.

## Go back to an older version

A newer host can change the database with your sessions, projects and settings, and an older host refuses it after that. So the host copies the database before each change. If the change fails, the database stays as it was and the older host still opens it.

The copies are in `profiles/Default/backups` of the state directory, which is `~/.local/state/jade` for the installed Jade. The host keeps the last three, one for each version of the database. In `000004-version-11.sqlite`, the first number says which copy is newer, and the second one is the version of the database in it. An older host that refuses the database names the copy that it can open.

What happened after the copy was made is not in it: the sessions, messages and settings since then are missing in the older version. Keep the newer database if you may want them again.

1. Quit Jade and stop the host with `jade stop`. The program is in `Jade.app/Contents/Helpers`.
2. Move the newer database away. Move the two files beside it too, if they are there. They hold its last writes, and would go into the copy.
3. Put the copy in its place.
4. Install the older version and open Jade.

```sh
cd ~/.local/state/jade/profiles/Default
mkdir newer
mv sessions.sqlite* newer/
cp backups/000004-version-11.sqlite sessions.sqlite
```
