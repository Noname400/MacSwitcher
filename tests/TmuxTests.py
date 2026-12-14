"""Exercise the shipped prefix aliases in a real UTF-8 terminal and isolated tmux server."""
import os
from pathlib import Path
import pty
import select
import shlex
import subprocess
import tempfile
import time

addon = Path(__file__).resolve().parents[1] / "Resources" / "tmux-ru.sh"
env = dict(os.environ, LC_ALL="en_US.UTF-8", TERM="xterm-256color")
env.pop("TMUX", None)

with tempfile.TemporaryDirectory() as work:
    socket = str(Path(work) / "tmux.sock")
    base = ["tmux", "-u", "-S", socket]

    def tmux(*args):
        return subprocess.check_output(base + list(args), env=env, text=True).strip()

    def until(check, description):
        end = time.monotonic() + 4
        while not check():
            if time.monotonic() >= end:
                raise AssertionError(description)
            time.sleep(0.03)

    tmux("-f", "/dev/null", "new-session", "-d", "-s", "test", "cat")
    pid = None
    try:
        # A custom prefix and a remapped Latin binding must work too.
        tmux("set-option", "-g", "prefix", "C-a")
        tmux("bind-key", "-T", "prefix", "c", "set-option", "-g", "@hit", "custom")
        tmux("bind-key", "-T", "prefix", "ж", "set-option", "-g", "@keep", "native")
        original_root = tmux("list-keys", "-T", "root")
        # Use the same entry point as the line copied from the macOS menu.
        command = f"sh {shlex.quote(str(addon))} #{{q:socket_path}}"
        tmux("run-shell", command)
        assert "@keep native" in tmux("list-keys", "-T", "prefix", "ж")
        assert "send-keys -K c" in tmux("list-keys", "-T", "prefix", "с")
        current_root = tmux("list-keys", "-T", "root")
        for entry in original_root.splitlines():
            assert entry.split() in [line.split() for line in current_root.splitlines()]
        assert not any(line.split()[3] == "ц" for line in current_root.splitlines())
        assert "send-keys -K w" in tmux("list-keys", "-T", "prefix", "ц")
        first = tmux("list-keys", "-T", "prefix")
        tmux("run-shell", command)
        assert tmux("list-keys", "-T", "prefix") == first
        pid, master = pty.fork()
        if pid == 0:
            os.execvpe("tmux", base + ["attach-session", "-t", "test"], env)
        until(lambda: bool(tmux("list-clients", "-F", "#{client_name}")), "client did not attach")
        if select.select([master], [], [], 1)[0]:
            os.read(master, 8192)
        os.write(master, b"\x01" + "с".encode())
        until(lambda: tmux("show-options", "-gqv", "@hit") == "custom", "C-a с did not invoke custom c")
        os.write(master, b"\x01" + "ж".encode())
        until(lambda: tmux("show-options", "-gqv", "@keep") == "native", "existing binding was overwritten")
        tmux("bind-key", "-T", "prefix", "c", "set-option", "-g", "@hit", "second")
        os.write(master, b"\x01" + "с".encode())
        until(lambda: tmux("show-options", "-gqv", "@hit") == "second", "alias kept a stale binding")
        tmux("set-option", "-g", "prefix", "C-b")
        tmux("bind-key", "-T", "prefix", "c", "new-window", "-n", "new-window")
        os.write(master, b"\x02" + "с".encode())
        until(lambda: tmux("display-message", "-p", "#{window_name}") == "new-window",
              "default Ctrl+B and Cyrillic с did not create a window")
        # Apply from inside a named server, with no socket argument, as a user would.
        tmux("run-shell", f"sh {shlex.quote(str(addon))}")
        for prefix_bytes, letter in [(b"\x02", "w"), (b"\x02", "ц"), (b"\x1b[98;5u", "ц")]:
            os.write(master, prefix_bytes + letter.encode())
            until(lambda: tmux("display-message", "-p", "#{pane_mode}")=="tree-mode",
                  f"{prefix_bytes!r} {letter} did not open the window tree")
            os.write(master, b"q")
            until(lambda: not tmux("display-message", "-p", "#{pane_mode}"), "chooser did not close")
        os.write(master, b"\x02" + "Э".encode())
        until(lambda: tmux("display-message", "-p", "#{window_panes}")=="2", "Russian Shift+quote did not split")
        os.write(master, b"\x02%")
        until(lambda: tmux("display-message", "-p", "#{window_panes}")=="3", "horizontal split did not work")
        os.write(master, "привет tmux".encode())
        until(lambda: "привет tmux" in tmux("capture-pane", "-p"), "ordinary text was consumed")
        print("tmux passed: default and custom prefixes, Cyrillic command, Ctrl+B W/Ц and extended physical Ctrl+B, both splits, existing bindings, live remap, ordinary input, reload")
    finally:
        tmux("kill-server")
        if pid:
            os.close(master)
            os.waitpid(pid, 0)

# Exercise the literal insertion order against a real line editor, including a
# right-hand suffix that must survive deletion and immediate undo.
import shutil
shells = [("bash", ["--noprofile", "--norc", "-i"])]
if shutil.which("zsh"):
    shells.append(("zsh", ["-f", "-i"]))
for shell, flags in shells:
    with tempfile.TemporaryDirectory() as work:
        base = ["tmux", "-u", "-S", str(Path(work) / "edits.sock")]
        # Wide enough for the longest test line after any inherited prompt.
        tmux("-f", "/dev/null", "new-session", "-d", "-x", "240", "-y", "16",
             shlex.join([shutil.which(shell)] + flags))
        try:
            def send(*arguments):
                tmux("send-keys", *arguments)

            def screen():
                return tmux("capture-pane", "-p")

            send("-l", "echo хвост")
            until(lambda: "echo хвост" in screen(), "command line did not appear")
            for _ in "хвост":
                send("Left")
            send("-l", "деплой ")
            until(lambda: "echo деплой хвост" in screen(), "original text did not appear")

            def replace(before, after, paste=True, screen_only=False, prefix="echo "):
                for _ in before:
                    send("Left")
                if paste:
                    tmux("set-buffer", "--", after)
                    tmux("paste-buffer", "-p")
                    until(lambda: prefix + after + before + "хвост" in screen(), "paste did not appear before original")
                    for _ in before:
                        send("Right")
                    if screen_only:
                        send("-l", "1")
                        until(lambda: after + before + "1хвост" in screen(), "cursor position not confirmed")
                        send("BSpace")
                    for _ in before:
                        send("BSpace")
                    until(lambda: prefix + after + "хвост" in screen(), "replacement or separator lost")
                else:
                    assert prefix + after + before + "хвост" not in screen()
                    for _ in before:
                        send("Right")
                    assert prefix + before + "хвост" in screen()

            replace("деплой ", "deploy ", paste=False)
            replace("деплой ", "deploy ")
            replace("deploy ", "деплой ")
            replace("деплой ", "git push ", screen_only=True)
            send("-l", "далее ")
            until(lambda: "echo git push далее хвост" in screen(), "caret did not remain after the replacement")
            send("C-e", "C-u")
            send("-l", "echo ltgkjq b хвост")
            for _ in "хвост":
                send("Left")
            replace("ltgkjq b ", "deploy и ")
            replace("deploy и ", "ltgkjq b ")
            send("C-e", "C-u")
            send("-l", "echo clj[kf vfnthbycrfz плата ! хвост")
            for _ in "хвост":
                send("Left")
            replace("clj[kf vfnthbycrfz плата ! ", "сдохла материнская плата! ")
            replace("сдохла материнская плата! ", "clj[kf vfnthbycrfz плата ! ")
            send("C-e", "C-u")
            send("-l", "echo хвост")
            for _ in "хвост":
                send("Left")
            prefix = "echo "
            for before, after in [
                ("vtnhbrb dsukzlzn ", "метрики выглядят "),
                ("gkj[j ns ", "плохо ты "),
                ("njxyj bcgjkmpjdfk ", "точно использовал "),
            ]:
                send("-l", before)
                replace(before, after, screen_only=True, prefix=prefix)
                prefix += after
            send("-l", "kit? ")
            until(lambda: "echo метрики выглядят плохо ты точно использовал kit? хвост" in screen(),
                  "later typing was lost after incremental replacement")
            print(f"tmux/{shell}: declined paste, deploy + Space, mixed phrases, incremental replacement, undo and caret passed")
        finally:
            tmux("kill-server")
