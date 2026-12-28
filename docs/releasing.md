# Releasing (for maintainers)

1. Set the new version in `Cargo.toml`, `Cargo.lock` (the `mypay` package) and `npm/package.json`. Update the [changelog](../CHANGELOG.md), especially the steps users must take.
2. Run the [checks](../CONTRIBUTING.md#checks). Get the change onto `main`, then tag that exact commit:

   ```bash
   git tag v0.2.0
   git push origin v0.2.0
   ```

3. Watch the **Release** workflow. It first runs the whole [CI](../.github/workflows/ci.yml), including Windows and macOS, and then builds the `ghcr.io/lehuunghi/mypay` image for `linux/amd64` and `linux/arm64`, compiles the program for Linux, macOS and Windows, and packs the npm package.
4. Check that the GitHub Release contains a program for each system, `mypay-<version>.tgz`, `install.ps1`, `install.sh`, `Mypay-Setup.cmd`, `mypay.ico`, `mypay.png`, `docker-compose.yml` and `SHA256SUMS`.
5. For the first release, make both the repository and the `mypay` container package **public**, and turn on **Settings → Security → Private vulnerability reporting**. The install commands do not work while either is private. To publish the documentation site, set **Settings → Pages → Source** to **GitHub Actions**, run the **Documentation site** workflow and link the site and its `/demo/` page in both READMEs. The site is public even when the repository is not.
6. Try the [install command](installation.md) on a machine that is not logged in to the registry, and [try the npm package with the fake bank](embedding-nodejs.md#try-it-without-a-bank).
