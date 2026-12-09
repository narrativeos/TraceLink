import { compareClauseIds, sortMatrixRows, extractClauseId } from '../src/utils/clauseOrder.js';

let pass = 0, fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++; else { fail++; console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`); }
}

// ---- 条款号自然序 ----
t('正文数字序', ['1','2','10'].sort(compareClauseIds), ['1','2','10']);
t('点分自然序', ['8.0.15','8.0.4','8.0.1'].sort(compareClauseIds), ['8.0.1','8.0.4','8.0.15']);
t('章 vs 子条款', ['1','1.0.1','1-2','2'].sort(compareClauseIds), ['1','1-2','1.0.1','2']);
t('去重后缀', ['10.0.6','10.0.6-2','10.0.7'].sort(compareClauseIds), ['10.0.6','10.0.6-2','10.0.7']);
t('前置合成ID', ['A-2','A-10','A-1'].sort(compareClauseIds), ['A-1','A-2','A-10']);
t('附录子条款', ['附录A','A.4.1','A.13.1','A.4.2','附录B'].sort(compareClauseIds), ['附录A','A.4.1','A.4.2','A.13.1','附录B']);
t('分组: 前置<正文<附录', ['A-01','附录B','1','A.1','附录','10'].sort(compareClauseIds), ['附录','A-01','1','10','A.1','附录B']);
t('未知格式兜底', ['xyz','abc'].sort(compareClauseIds), ['abc','xyz']);

// ---- 矩阵行排序（真实格式）----
const standards = [{ standard_no: 'GB 50150-2016' }, { standard_no: 'Q/GDW 11651.1—2017' }];
const rows = [
  { standard: 'Q/GDW 11651.1—2017', item: '绝缘油验收——击穿电压 (A.4.1)' },
  { standard: 'GB 50150-2016', item: '绕组直流电阻 (10.0.6)' },
  { standard: 'GB 50150-2016', item: '封面 (A-01)' },
  { standard: 'GB 50150-2016', item: '绝缘电阻 (15.0.4)' },
  { standard: 'GB 50150-2016', item: '变压器油 (8.0.15)' },
  { standard: 'GB 50150-2016', item: '绝缘油 (8.0.4)' },
  { standard: 'Q/GDW 11651.1—2017', item: '范围 (1)' },
  { standard: 'GB 50150-2016', item: '附录B (附录B)' },
];
t('矩阵行排序', sortMatrixRows(rows, standards).map(r => r.item), [
  '封面 (A-01)', '绝缘油 (8.0.4)', '变压器油 (8.0.15)', '绕组直流电阻 (10.0.6)', '绝缘电阻 (15.0.4)', '附录B (附录B)', '范围 (1)', '绝缘油验收——击穿电压 (A.4.1)'
]);
t('extractClauseId', extractClauseId('绝缘电阻 (15.0.4)'), '15.0.4');
t('未知标准排后', sortMatrixRows([{standard:'X',item:'a (1)'},{standard:'GB 50150-2016',item:'b (2)'}], standards).map(r=>r.standard), ['GB 50150-2016','X']);

console.log(`\nclauseOrder: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
