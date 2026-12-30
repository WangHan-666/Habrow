# Scriptlets

`ubo-scriptlets.json` holds the scriptlets of [uBlock Origin](https://github.com/gorhill/uBlock),
copyright Raymond Hill and contributors, GPL-3.0-or-later (see `LICENSE`).

Source: tag `1.78.0`, commit `832faa22c8a42c1b580b396c7c6e4d822cc7edbd`.

To update, check out the new tag, then:

    node scripts/scriptlets.mjs <checkout> > core/resources/ubo-scriptlets.json

The code is part of the program on purpose: nothing that runs in a page is downloaded.
The filter lists that say which scriptlet to run are downloaded.
