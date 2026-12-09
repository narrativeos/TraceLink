-- 真实 GB50150 (STD-UDC) 层级数据填充（端到端测试用）
-- 报告：洛口主变试验报告4（110kV 油浸式主变，subject→变压器）
PRAGMA foreign_keys=ON;

-- 1. 章节（scope/scope_source）：第8章变压器应放行；断路器/电缆/发电机/GIS/互感器应排除；第19章 inherited 不门控
INSERT OR REPLACE INTO standard_chapters (standard_id, chapter_id, title, scope, scope_source) VALUES
('STD-UDC', '8',  '电力变压器',             '本章适用于电力变压器的交接试验',           'declared'),
('STD-UDC', '11', '真空断路器',             '本章适用于真空断路器的交接试验',           'declared'),
('STD-UDC', '12', '六氟化硫断路器',         '本章适用于六氟化硫断路器的交接试验',       'declared'),
('STD-UDC', '13', '六氟化硫封闭式组合电器', '本章适用于气体绝缘金属封闭开关设备的交接试验', 'declared'),
('STD-UDC', '17', '电力电缆线路',           '本章适用于电力电缆线路的交接试验',         'declared'),
('STD-UDC', '4',  '同步发电机及调相机',     '本章适用于同步发电机及调相机的交接试验',   'declared'),
('STD-UDC', '10', '互感器',                 '本章适用于互感器的交接试验',               'declared'),
('STD-UDC', '19', '绝缘油和SF6气体',        NULL,                                       'inherited');

-- 2. 章节主题概念（L3）：第8章变压器概念（与报告 c-绕组/c-铁心 祖孙匹配）；第13章GIS、第10章互感器（与报告无交集）
INSERT OR REPLACE INTO chapter_ontology (standard_id, chapter_id, concept_id) VALUES
('STD-UDC', '8',  'c-油浸式变压器'),
('STD-UDC', '8',  'c-干式电力变压器'),
('STD-UDC', '13', 'c-气体绝缘金属封闭开关设备'),
('STD-UDC', '10', 'c-互感器');

-- 3. 条款级标引（L4）：第8章可测条款 → 概念
INSERT OR REPLACE INTO clause_ontology (standard_id, clause_id, concept_id, property_id, property_value, relation) VALUES
('STD-UDC', '8.0.4',  'c-绕组',             '', NULL, 'applies_to'),
('STD-UDC', '8.0.7',  'c-铁心',             '', NULL, 'applies_to'),
('STD-UDC', '8.0.8',  'c-套管',             '', NULL, 'applies_to'),
('STD-UDC', '8.0.9',  'c-有载调压切换装置', '', NULL, 'applies_to'),
('STD-UDC', '8.0.10', 'c-绝缘电阻测量',     '', NULL, 'applies_to'),
('STD-UDC', '8.0.13', 'c-绕组',             '', NULL, 'applies_to');

-- 4. 检测项级标引（L5）：报告检测项 → 概念
INSERT OR REPLACE INTO item_ontology (item_id, concept_id, property_id, property_value, relation) VALUES
('RI-001', 'c-绕组',             '', NULL, 'measures'),
('RI-009', 'c-绕组',             '', NULL, 'measures'),
('RI-010', 'c-绕组',             '', NULL, 'measures'),
('RI-003', 'c-绝缘电阻测量',     '', NULL, 'measures'),
('RI-004', 'c-绝缘电阻测量',     '', NULL, 'measures'),
('RI-005', 'c-绝缘电阻测量',     '', NULL, 'measures'),
('RI-006', 'c-绝缘电阻测量',     '', NULL, 'measures'),
('RI-012', 'c-铁心',             '', NULL, 'measures'),
('RI-013', 'c-套管',             '', NULL, 'measures'),
('RI-014', 'c-套管',             '', NULL, 'measures'),
('RI-021', 'c-有载调压切换装置', '', NULL, 'measures');

-- 5. 条款引用边（L6）：8.0.3（变压器绝缘油）引用 19.0.1（绝缘油试验）
INSERT OR REPLACE INTO clause_relations (standard_id, from_clause_id, to_clause_id, relation) VALUES
('STD-UDC', '8.0.3', '19.0.1', 'references');
