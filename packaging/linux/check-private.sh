#!/bin/sh
set -e
dir=$1
found=$(find "$dir" -type f \( -iname 'passwords.vault*' -o -iname 'never-save-passwords.txt' -o -iname 'bookmarks.tsv' -o -iname 'bookmarks.html' -o -iname 'history*.tsv' -o -iname 'containers.json' -o -iname 'settings.conf' -o -iname 'site-engines.conf' -o -iname 'cookie_jar.json' -o -iname 'Cookies' -o -iname 'Login Data*' -o -iname 'Web Data' -o -iname 'History' -o -iname 'key4.db' -o -iname 'logins.json' -o -iname 'places.sqlite' -o -iname 'session*.json' \) -print)
if [ -n "$found" ]; then
    echo "Refusing to package: profile data found:" >&2
    echo "$found" >&2
    exit 1
fi
