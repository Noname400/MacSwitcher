#!/bin/sh
# Install aliases into the selected live server. With no argument, tmux
# resolves the socket from the active session (also works on a named socket).
set -eu
PATH="${PATH:-/usr/bin:/bin}:/opt/homebrew/bin:/usr/local/bin:/opt/local/bin"
export PATH
socket=${1:-$(tmux display-message -p '#{socket_path}')}
[ -n "$socket" ] || { echo "Откройте сеанс tmux." >&2; exit 1; }
commands=$(tmux -S "$socket" list-commands)
if ! printf '%s\n' "$commands" | awk '/^send-keys / && /\[-[^]]*K/ {found=1} END {exit !found}'; then
    echo 'Требуется tmux 3.4 или новее.' >&2; exit 1
fi
prefix=$(tmux -S "$socket" show-options -gv prefix)
prefix2=$(tmux -S "$socket" show-options -gv prefix2)
bindings=$(tmux -S "$socket" list-keys)
printf '%s\n' "$bindings" | awk -v prefix="$prefix" -v prefix2="$prefix2" '
BEGIN {
    n = split("q w e r t y u i o p a s d f g h j k l z x c v b n m", en)
    split("й ц у к е н г ш щ з ф ы в а п р о л д я ч с м и т ь", ru)
    split("Й Ц У К Е Н Г Ш Щ З Ф Ы В А П Р О Л Д Я Ч С М И Т Ь", upper)
}
$1 == "bind-key" {
    for (i = 2; i < NF; i++) {
        if ($i != "-T") continue
        table = $(i+1)
        if (table == "root" || table == "prefix") {
            key = $(i+2)
            sub(/^\\/, "", key)
            bound[table,key] = 1
        }
        break
    }
}
function aliasKey(table, src, dst,    emitted) {
    if (bound[table,dst]) return
    if (!bound[table,src] && !(table == "root" && (src == prefix || src == prefix2))) return
    emitted = src
    if (src == "\"" || src == "\047" || src == ";" || src == "," || src == "<" || src == ">") emitted = "\\" src
    if (table == "root")
        print "bind-key -T root " dst " send-keys -K " emitted
    else
        print "bind-key -T prefix " dst " { switch-client -T prefix ; send-keys -K " emitted " }"
}
END {
    for (i=1; i<=n; i++) {
        aliasKey("prefix",en[i],ru[i])
        aliasKey("prefix",toupper(en[i]),upper[i])
        for (m=1; m<=2; m++) {
            mod = m == 1 ? "C-" : "M-"
            aliasKey("prefix",mod en[i],mod ru[i])
            aliasKey("root",mod en[i],mod ru[i])
        }
    }
    aliasKey("prefix","[","х"); aliasKey("prefix","]","ъ")
    aliasKey("prefix","\047","э"); aliasKey("prefix","\"","Э")
    aliasKey("prefix",";","ж"); aliasKey("prefix",":","Ж")
    aliasKey("prefix",",","б"); aliasKey("prefix",".","ю")
    aliasKey("prefix","<","Б"); aliasKey("prefix",">","Ю")
}' | tmux -S "$socket" source-file -
