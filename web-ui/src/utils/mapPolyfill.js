// pdfjs-dist 6.x 依赖若干较新的 Web/ES 内置 API。部分 WebView（例如较旧的
// WKWebView / 内嵌浏览器内核）尚未实现，运行时会抛出类似：
//   TypeError: this.#methodPromises.getOrInsertComputed is not a function
// 这里在“缺失时”补齐等价实现（已存在则不覆盖），保证主线程与在主线程内运行的
// pdfjs worker 都能正常工作。所有补丁均为幂等、无副作用的守卫式赋值。

// Map.prototype.getOrInsertComputed(key, creator)
//   若 key 不存在则调用 creator() 计算并写入，返回对应值。
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/utils/pdfRender.js

if (typeof Map.prototype.getOrInsertComputed !== "function") {
  Map.prototype.getOrInsertComputed = function (key, creator) {
    if (!this.has(key)) {
      this.set(key, creator());
    }
    return this.get(key);
  };
}

// Map.prototype.getOrInsertAsync(key, creator)
//   同上，但 creator() 返回 Promise，缓存并返回该 Promise。
if (typeof Map.prototype.getOrInsertAsync !== "function") {
  Map.prototype.getOrInsertAsync = function (key, creator) {
    if (!this.has(key)) {
      this.set(key, Promise.resolve(creator()));
    }
    return this.get(key);
  };
}

// 以下为防御性补丁：pdfjs 6.x 亦用到这些较新 API。当前报错环境已具备它们，
// 但为兼容更旧的内核一并补齐（存在则跳过）。
if (typeof Promise.withResolvers !== "function") {
  Promise.withResolvers = function () {
    let resolve;
    let reject;
    const promise = new Promise((res, rej) => {
      resolve = res;
      reject = rej;
    });
    return { promise, resolve, reject };
  };
}

if (typeof Promise.try !== "function") {
  Promise.try = function (fn, ...args) {
    return new Promise((resolve, reject) => {
      try {
        resolve(fn(...args));
      } catch (err) {
        reject(err);
      }
    });
  };
}

if (typeof URL.parse !== "function") {
  URL.parse = function (url, base) {
    try {
      return new URL(url, base);
    } catch {
      // 规范行为：URL.parse 对非法 URL 返回 null（与 WHATWG 语义一致），非错误吞没
      return null;
    }
  };
}

// Uint8Array.prototype.toHex() —— 将字节序列转为小写十六进制字符串。
// pdfjs 用它计算文档指纹（MD5/ID）。
if (typeof Uint8Array.prototype.toHex !== "function") {
  Uint8Array.prototype.toHex = function () {
    let s = "";
    for (let i = 0; i < this.length; i++) {
      s += this[i].toString(16).padStart(2, "0");
    }
    return s;
  };
}

// Math.sumPrecise —— 精确求和（ES2025）。
// 注意：pdfjs 一律以“单个数组”调用（如 Math.sumPrecise(arr) / Math.sumPrecise(arr.map(...))），
// 期望返回数组元素之和；这里同时兼容展开调用 Math.sumPrecise(1, 2, 3)。
// 缺失时以常规累加实现（对整数长度/宽度精确）。
if (typeof Math.sumPrecise !== "function") {
  Math.sumPrecise = function (...items) {
    const list = items.length === 1 && Array.isArray(items[0]) ? items[0] : items;
    let sum = 0;
    for (const item of list) {
      const n = Number(item);
      if (Number.isNaN(n)) return NaN;
      sum += n;
    }
    return sum;
  };
}

// Set.prototype.intersection(...sets) —— 返回同时存在于本 Set 与所有入参 Set
// 中的元素组成的新 Set（ES2025）。pdfjs 处理命名目标（named destinations）时使用。
if (typeof Set.prototype.intersection !== "function") {
  Set.prototype.intersection = function (...sets) {
    const result = new Set();
    for (const item of this) {
      if (sets.every((s) => s.has(item))) {
        result.add(item);
      }
    }
    return result;
  };
}

export {};
