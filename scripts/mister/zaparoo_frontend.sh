#!/bin/bash
# Starts Zaparoo Frontend from the MiSTer Scripts menu, for a MiSTer.ini with no
# main=zaparoo/MiSTer_Zaparoo line. Frontend needs Zaparoo's build of Main, so
# this stops the Main that is running and starts that one in its place. Quitting
# Frontend or rebooting returns to the normal MiSTer menu.

zaparoo_main=/media/fat/zaparoo/MiSTer_Zaparoo

for file in "$zaparoo_main" /media/fat/zaparoo/frontend /media/fat/zaparoo/menu_zaparoo.rbf; do
    if [ ! -f "$file" ]; then
        echo "Zaparoo Frontend is not installed: $file is missing."
        exit 1
    fi
done

# An older build ignores the session and hands straight back to stock Main.
if ! grep -q ZAPAROO_SESSION "$zaparoo_main"; then
    echo "$zaparoo_main is too old. Update Zaparoo Frontend, then try again."
    exit 1
fi

if [ "$(cat /tmp/CORENAME 2> /dev/null)" != "MENU" ]; then
    echo "Return to the MiSTer menu first, then run this script again."
    exit 1
fi

# Main is the MiSTer program that holds the command pipe open. Its file name
# depends on MiSTer.ini.
main_pid=
for proc in /proc/[0-9]*; do
    exe=$(readlink "$proc/exe") || continue
    exe=${exe% (deleted)}
    case "${exe##*/}" in
        MiSTer*) ;;
        *) continue ;;
    esac
    for fd in "$proc"/fd/*; do
        if [ "$(readlink "$fd")" = /dev/MiSTer_cmd ]; then
            main_pid=${proc#/proc/}
            break 2
        fi
    done
done

if [ -z "$main_pid" ]; then
    echo "MiSTer Main is not running."
    exit 1
fi
if [ "$exe" = "$zaparoo_main" ]; then
    echo "Zaparoo's MiSTer Main is already running."
    echo "Turn Frontend on in System Settings > Zaparoo."
    exit 1
fi

echo "Starting Zaparoo Frontend..."
sync

# Detached, because this script is a child of the Main it stops. The clean
# environment and both CPUs match how Main starts at boot.
# shellcheck disable=SC2016
setsid taskset 3 env -i HOME=/ TERM=linux PATH=/sbin:/usr/sbin:/bin:/usr/bin ZAPAROO_SESSION=1 \
    bash -c '
        kill "$1"
        for _ in $(seq 30); do
            kill -0 "$1" 2> /dev/null || break
            sleep 0.1
        done
        kill -9 "$1" 2> /dev/null
        cd /
        exec "$2" menu.rbf
    ' zaparoo_frontend "$main_pid" "$zaparoo_main" < /dev/null > /dev/null 2>&1 &
