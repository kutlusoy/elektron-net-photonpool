window.Views = window.Views || {};
(() => {
'use strict';
const GROUPS = [
  ['Fee estimation', [
    ['GET', '/api/v1/fees/recommended', 'Recommended fee rates for fastest, half hour, hour and economy, in lepton per virtual byte. The same shape as mempool.space.'],
    ['GET', '/api/v1/fees/precise', 'The same values with decimals.'],
    ['GET', '/api/v1/fees/target/3', 'Fee rate to be confirmed within n blocks (1 to 1008): the cheapest of the first n projected blocks, the estimate of the node, and the larger of both as "recommended".'],
    ['GET', '/api/v1/fees/mempool-blocks', 'The projected blocks: size, transaction count, total fees, median fee rate and fee range.'],
    ['GET', '/api/mempool', 'Mempool size, total fees and the fee histogram, highest fee rate first.'],
    ['GET', '/api/mempool/txids', 'All transaction ids in the mempool.'],
    ['GET', '/api/mempool/recent', 'The ten newest mempool transactions.'],
    ['GET', '/api/v1/replacements', 'Transactions replaced in the mempool (RBF), newest first.'],
    ['GET', '/api/v1/cpfp/', 'Ancestors, descendants and the effective fee rate of an unconfirmed transaction. Append the txid.'],
  ]],
  ['Blocks', [
    ['GET', '/api/blocks/tip/height', 'Height of the chain tip as text.'],
    ['GET', '/api/blocks/tip/hash', 'Hash of the chain tip as text.'],
    ['GET', '/api/v1/blocks', 'The ten newest blocks. Append a start height for older ones.'],
    ['GET', '/api/block-height/', 'Block hash at a height, as text. Append the height.'],
    ['GET', '/api/block/', 'A block by hash. Append the hash; /status, /txids, /txs[/:start] and /raw follow it.'],
    ['GET', '/api/v1/difficulty-adjustment', 'Progress and estimate of the next difficulty adjustment.'],
    ['GET', '/api/v1/mining/difficulty-adjustments', 'Difficulty at the start of each epoch kept in the history.'],
    ['GET', '/api/v1/mining/pools/1w', 'Blocks per pool, tag or payout address. Periods: 24h, 3d, 1w, 1m, 3m, 6m, 1y, all.'],
    ['GET', '/api/v1/mining/hashrate/1m', 'Hash rate and difficulty over time. Same periods.'],
    ['GET', '/api/v1/block/', 'A block with extras: reward, average fee, coinbase address and signature, pool. Append the hash; /summary lists its transactions with fee, size and flags.'],
    ['GET', '/api/v1/blocks-bulk/510/512', 'Blocks of a height range, newest first, 100 at most. The upper bound is optional.'],
    ['GET', '/api/block/', 'Also /header (hex), /txid/:index and /raw after the hash.'],
    ['GET', '/api/v1/mining/reward-stats/100', 'Rewards, fees and transactions over the newest n blocks.'],
    ['GET', '/api/v1/mining/blocks/timestamp/', 'The block at or before a Unix time. Append the time.'],
    ['GET', '/api/v1/mining/blocks/fees/1m', 'Average fees per block over time. Also /rewards/ and /sizes-weights/ with the same periods.'],
    ['GET', '/api/v1/mining/pool/', 'One pool, tag or payout address by the name /mining/pools lists. Append the name; /blocks[/:height] lists its blocks.'],
    ['GET', '/api/v1/statistics/1d', 'The mempool history: transactions, size and fees over time, newest first.'],
    ['GET', '/api/v1/backend-info', 'Name and version of this instance.'],
  ]],
  ['Transactions and addresses', [
    ['GET', '/api/tx/', 'A transaction by id. Append the id; /status, /hex, /raw, /outspends and /outspend/:vout follow it.'],
    ['GET', '/api/tx/', 'Also /merkle-proof and /merkleblock-proof after the id; /api/v1/tx/:txid/rbf shows what it replaced or what replaced it.'],
    ['GET', '/api/txs/outspends?txids=', 'Spent or unspent for the outputs of several transactions, 50 at most, comma separated.'],
    ['GET', '/api/v1/transaction-times?txId[]=', 'When the mempool first saw each transaction, 0 where it is not there.'],
    ['GET', '/api/v1/fullrbf/replacements', 'Replacements of transactions that did not signal RBF.'],
    ['GET', '/api/address/', 'Also /txs/summary after the address: txid, height, time and value of its confirmed transactions.'],
    ['POST', '/api/tx', 'Broadcast a signed transaction. Body: raw hex. Answer: the txid, or the node refusal as 400.'],
    ['GET', '/api/address/', 'Address figures from the address index. Append the address; /txs, /txs/chain[/:last], /txs/mempool and /utxo follow it.'],
    ['GET', '/api/v1/validate-address/', 'Whether a string is an address of this network. Append the address.'],
    ['GET', '/api/v1/prices', 'The configured fiat rate, when the operator enabled it.'],
  ]],
  ['Live feed', [
    ['WS', '/api/v1/ws', 'WebSocket. Send {"action":"want","data":["blocks","stats","mempool-blocks"]}. The server answers with mempoolInfo, fees, da, mempool-blocks, blocks and block as they change. Address and transaction tracking are not served.'],
    ['GET', '/explorer/v1/events', 'Server-sent events with a full snapshot at every change.'],
  ]],
  ['Explorer API (native)', [
    ['GET', '/explorer/v1/info', 'What runs on this instance: network, tip, index state, features.'],
    ['GET', '/explorer/v1/fees', 'The recommended fee rates with an "estimated" flag.'],
    ['GET', '/explorer/v1/mempool', 'Mempool figures and histogram.'],
    ['GET', '/explorer/v1/mempool/blocks', 'Projected blocks.'],
    ['GET', '/explorer/v1/blocks', 'The newest blocks with fees, fill and pool.'],
    ['GET', '/explorer/v1/graphs?range=1d', 'Block series for the graphs (ranges 6h, 1d, 7d, 30d, all).'],
    ['GET', '/explorer/v1/mining?range=7d', 'Blocks per miner.'],
    ['GET', '/explorer/v1/difficulty', 'Difficulty epoch, halving and supply.'],
    ['GET', '/explorer/v1/chaintips', 'Forks and replaced blocks.'],
    ['POST', '/explorer/v1/tx', 'Broadcast. Body: raw hex or {"hex": "..."}.'],
  ]],
  ['Exports (CSV)', [
    ['GET', '/explorer/v1/export/graphs.csv?range=1d', 'Graph series: difficulty, hash rate, interval, fees, transactions per block.'],
    ['GET', '/explorer/v1/export/mining.csv?range=7d', 'Blocks and fees per miner.'],
    ['GET', '/explorer/v1/export/blocks.csv?count=100', 'Blocks, oldest first. Parameters: from (height) and count (up to 1000).'],
    ['GET', '/explorer/v1/export/address/', 'History of an address from the index. Append {address}/txs.csv.'],
  ]],
];

const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
  <main class="ex">
    ${Ex.searchHtml()}
    <h1 class="xh"><span>API</span></h1>
    <p class="dim">Public, read-only and rate limited per client address. Amounts are leptons (1 ELEK = 100,000,000 leptons), fee rates lepton per virtual byte. The /api/ paths follow the mempool.space REST API, so wallets and scripts written for it work against this node. Unlisted paths of that API are not served.</p>
    <p class="dim">Base URL: <code id="api-base"></code></p>
    ${GROUPS.map(([name, rows]) => `<section class="xb xw" aria-label="${esc(name)}"><h2><span>${esc(name.toUpperCase())}</span></h2><div class="api">${rows.map(([m, path, text]) => `
      <div class="apirow"><span class="apim m-${m.toLowerCase()}">${m}</span><code>${m === 'GET' && !/\/$/.test(path) ? `<a href="${esc(path)}" target="_blank" rel="noopener">${esc(path)}</a>` : esc(path)}</code><span class="apit">${esc(text)}</span></div>`).join('')}</div></section>`).join('')}
  </main>`;

function mount(root) {
  const i = Modules.info;
  if (i) $('#pool-name').textContent = i.name;
  $('#who').textContent = 'photon';
  const tag = $('#mode-tag');
  tag.textContent = 'LIVE';
  tag.className = 'tag live';
  root.innerHTML = TEMPLATE();
  document.getElementById('api-base').textContent = location.origin;
}
function unmount() {}
Views.apidocs = { mount, unmount };
})();
