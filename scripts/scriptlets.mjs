// Turns uBlock Origin's scriptlets into the form adblock-rust loads.
// Usage: node scripts/scriptlets.mjs <uBlock checkout> > core/resources/ubo-scriptlets.json
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const source = resolve(process.argv[2], 'src/js/resources/scriptlets.js');
const { builtinScriptlets } = await import(pathToFileURL(source));

const resources = builtinScriptlets.map(s => ({
    name: s.name,
    aliases: s.aliases ?? [],
    kind: { mime: s.name.endsWith('.fn') ? 'fn/javascript' : 'application/javascript' },
    content: Buffer.from(s.fn.toString()).toString('base64'),
    dependencies: s.dependencies ?? [],
    // Only rules from a trusted list may use it.
    ...(s.requiresTrust ? { permission: 1 } : {}),
}));
resources.sort((a, b) => a.name.localeCompare(b.name, 'en'));
process.stdout.write(JSON.stringify(resources, null, 1) + '\n');
