// httpwg cache-tests の tests/index.mjs を読み、テスト定義を JSON で標準出力へ書く（docs/Task.md T-19）。
// テスト定義は JS（テンプレート関数で組む）なので node で評価して JSON にする。関数値は落ちる。
//   node export_cache_tests.mjs <cache-tests>/tests/index.mjs > cache-tests.json
import { pathToFileURL } from 'node:url'

const suites = (await import(pathToFileURL(process.argv[2]).href)).default
process.stdout.write(JSON.stringify(suites.map(s => ({ id: s.id, name: s.name, tests: s.tests }))))
