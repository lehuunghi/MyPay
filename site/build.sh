#!/usr/bin/env bash
# Builds the documentation site from docs/ into site/out: /vi/ (the default) and /en/, with the demo of
# the dashboard in /demo/.
# Needs mdBook: cargo install mdbook
set -euo pipefail
cd "$(dirname "$0")"
repo='https://github.com/lehuunghi/MyPay/blob/main'

rm -rf src out theme
mkdir src out theme
cp ../public/logo.svg theme/favicon.svg
cp -R ../docs src/en
mv src/en/vi src/vi
mv src/en/images out/images

# Files outside docs/ are only on GitHub, except the pictures of the guide, which the demo has too. Both
# languages share one images folder.
sed -i "s#](\.\./\.\./#]($repo/#g" src/vi/*.md
sed -i -e "s#](\.\./#]($repo/#g" -e 's#](images/#](../images/#g' src/en/*.md
sed -i "s#]($repo/public/guide/#](../demo/guide/#g" src/en/*.md src/vi/*.md

for language in vi en; do
  MDBOOK_BOOK__LANGUAGE=$language MDBOOK_BOOK__SRC=src/$language \
    mdbook build . --dest-dir "$PWD/out/$language"
done
# The demo runs entirely in the browser, so the same page as /demo works here too (see demo_html() in
# src/web/mod.rs). The policy keeps it from calling any server.
mkdir out/demo
cp -R ../public/guide out/demo
cp ../public/logo.svg ../public/admin.css ../public/admin.js ../public/demo/kit.js ../public/demo/demo.js out/demo
{ echo 'const VI ='; cat ../public/vi.json; echo ';'; cat ../public/prefs.js; } > out/demo/prefs.js
policy="default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src https://fonts.gstatic.com; img-src 'self' data:; connect-src 'none'; base-uri 'self'; form-action 'none'"
sed -e "s#<head>#<head>\n    <meta http-equiv=\"Content-Security-Policy\" content=\"$policy\" />#" \
  -e 's#href="/logo.svg#href="logo.svg#' -e 's#href="/admin.css#href="admin.css#' -e 's#src="/prefs.js#src="prefs.js#' \
  -e 's#<script src="/admin.js#<script src="kit.js" defer></script><script src="demo.js" defer></script><script src="admin.js#' \
  ../admin-ui/admin.html > out/demo/index.html
for text in 'connect-src' 'href="logo.svg' 'href="admin.css' 'src="prefs.js' 'src="demo.js'; do grep -qF "$text" out/demo/index.html; done

echo '<!doctype html><meta charset="utf-8"><title>Mypay</title><meta http-equiv="refresh" content="0; url=vi/index.html"><a href="vi/index.html">Tiếng Việt</a> | <a href="en/index.html">English</a> | <a href="demo/">Demo</a>' > out/index.html
