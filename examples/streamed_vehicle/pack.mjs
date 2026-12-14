// SPDX-License-Identifier: GPL-3.0-or-later
// Node 24, built-ins only. Creates a new resource in a server resources folder.
// Takes an original procedural car or a local GLB for which the operator has rights.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { compile } from './authoring/import-glb.mjs';
import { build } from './authoring/tern.mjs';
import { glb } from './authoring/glb.mjs';

const [output,profile,source]=process.argv.slice(2);
if (!output || !['tern','gt3rs','spectral','gltf'].includes(profile) || (profile!=='tern' && !source)) {
    throw Error('node pack.mjs <resources-directory> <tern | gt3rs | spectral | gltf> [local.glb]');
}
const folder=resolve(output,'vehicle-lab');
const {data,report}=compile(profile==='tern'?glb(build()):readFileSync(source),profile==='tern'?'gltf':profile);
const script=readFileSync(new URL('resource/server.luau',import.meta.url),'utf8');
if (script.split('__SHA256__').length!==2) throw Error('expected one SHA-256 placeholder');
mkdirSync(resolve(output),{recursive:true});
mkdirSync(folder); // Never replace a running resource.
mkdirSync(join(folder,'stream','vehicles'),{recursive:true});
function create(path,contents) {writeFileSync(join(folder,path),contents,{flag:'wx'})}
create('stream/vehicles/preview.s6car',data);
create('server.luau',script.replace('__SHA256__',report.sha256));
create('resource.toml',[
    'description = "Local vehicle stream"',
    'version = "0.2"',
    'stream = true',
    'stream_required = true',
    'server_scripts = ["server.luau"]',
    '',
].join('\n'));
console.log(JSON.stringify(report,null,2));
