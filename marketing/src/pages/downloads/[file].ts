import { readFile } from 'node:fs/promises';
import { dmgPath, fileName, localRelease } from '../../release';

export function getStaticPaths() {
  return localRelease ? [{ params: { file: fileName } }] : [];
}

export async function GET() {
  return new Response(await readFile(dmgPath), {
    headers: {
      'Content-Type': 'application/x-apple-diskimage',
      'Content-Disposition': `attachment; filename="${fileName}"`,
    },
  });
}
