/**
 * Per-file extraction (SPEC §4.1). A pure function of (file extension, content, options):
 * the result is cached by blob SHA, which is what makes incremental and full analysis
 * produce identical facts (AC-12).
 */
import ts from "typescript";
import { hash, normalizeCode } from "../util.ts";
import type { SymbolKind } from "../model.ts";

export const EXTRACTOR_VERSION = "ts-extract/5";

export interface ExtractOptions {
  routerReceivers: RegExp;
  eventReceivers: RegExp;
  httpClients: string[];
  httpClientObjects: RegExp;
}

export const DEFAULT_EXTRACT_OPTIONS: ExtractOptions = {
  routerReceivers: /^(router|app|server|api|routes?|[a-z]\w*Router)$/,
  eventReceivers: /^(bus|[a-z]\w*Bus|broker|[a-z]\w*Broker|pubsub|pubSub|events)$/,
  httpClients: ["fetch", "$fetch", "ofetch"],
  httpClientObjects: /^(axios|http|httpClient|client|ky)$/,
};

export interface ExtractedSymbol {
  kind: SymbolKind;
  name: string;
  qualifiedName: string;
  startLine: number;
  endLine: number;
  exported: boolean;
  doc: string | null;
  docLines: [number, number] | null;
  signature: string | null;
  syntaxHash: string;
  /** Property names (types/classes) for Entity / ValueObject heuristics. */
  members?: string[];
  readonlyMembers?: number;
  /** Parameter type names (functions) used to propose actsOn. */
  paramTypes?: string[];
  /** Decorators on classes / methods, e.g. Controller("orders"). */
  decorators?: { name: string; arg: string | null }[];
}

export type CalleeRef =
  | { kind: "id"; name: string }
  | { kind: "this"; name: string }
  | { kind: "member"; object: string; name: string };

export interface ExtractedCall {
  from: string;
  callee: CalleeRef;
  line: number;
}

export type ValueRef =
  | { kind: "literal"; value: string; folded: boolean }
  // value uses "{}" for substitutions; holes[i] names the identifier behind the i-th "{}" when known
  | { kind: "template"; value: string; folded: boolean; holes: (string | null)[] }
  | { kind: "dynamic"; text: string };

export interface ExtractedHttpRequest {
  from: string;
  client: string;
  method: string | null; // null → dynamic
  url: ValueRef;
  line: number;
  endLine: number;
}

export interface ExtractedRoute {
  from: string;
  receiver: string;
  method: string;
  path: ValueRef;
  handler: { kind: "ref"; name: string } | { kind: "inline"; qualifiedName: string } | { kind: "none" };
  line: number;
  endLine: number;
  adapter: string;
}

export interface ExtractedPublish {
  from: string;
  receiver: string;
  topic: ValueRef;
  line: number;
  endLine: number;
}

export interface ExtractedSubscribe {
  from: string;
  receiver: string;
  topic: ValueRef;
  handler: { kind: "ref"; name: string } | { kind: "inline"; qualifiedName: string } | { kind: "none" };
  line: number;
  endLine: number;
}

export interface ExtractedGuard {
  function: string;
  /** Condition under which the operation is rejected, as written. */
  rejectWhen: string;
  throws: string;
  message: string | null;
  line: number;
  endLine: number;
  conditionLine: number;
  method: "guard-clause" | "assertion";
  syntaxHash: string;
}

export interface ExtractedImport {
  local: string;
  imported: string; // "default", "*" or the exported name
  from: string;
}

export interface FileFacts {
  version: string;
  parseErrors: { line: number; column: number; message: string }[];
  lineCount: number;
  symbols: ExtractedSymbol[];
  imports: ExtractedImport[];
  exportsFrom: { name: string; from: string; imported: string }[];
  calls: ExtractedCall[];
  httpRequests: ExtractedHttpRequest[];
  routes: ExtractedRoute[];
  publishes: ExtractedPublish[];
  subscribes: ExtractedSubscribe[];
  guards: ExtractedGuard[];
  /** Exported top-level string constants, so other files can fold `${BASE}/path`. */
  constants: Record<string, string>;
  unsupported: { line: number; detail: string; reason: string }[];
}

const HTTP_METHODS = new Set(["get", "post", "put", "patch", "delete", "head", "options", "all"]);
const NEST_METHODS: Record<string, string> = {
  Get: "GET",
  Post: "POST",
  Put: "PUT",
  Patch: "PATCH",
  Delete: "DELETE",
  Head: "HEAD",
  Options: "OPTIONS",
  All: "ALL",
};
const PARAM_PROPERTY_MODIFIERS = new Set<ts.SyntaxKind>([
  ts.SyntaxKind.PublicKeyword,
  ts.SyntaxKind.PrivateKeyword,
  ts.SyntaxKind.ProtectedKeyword,
  ts.SyntaxKind.ReadonlyKeyword,
  ts.SyntaxKind.OverrideKeyword,
]);
const PUBLISH_METHODS = new Set(["publish", "emit"]);
const SUBSCRIBE_METHODS = new Set(["subscribe", "on"]);

export function extractFile(fileName: string, content: string, options: ExtractOptions = DEFAULT_EXTRACT_OPTIONS): FileFacts {
  const kind = fileName.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const sf = ts.createSourceFile(fileName, content, ts.ScriptTarget.Latest, true, kind);
  const facts: FileFacts = {
    version: EXTRACTOR_VERSION,
    parseErrors: [],
    lineCount: sf.getLineAndCharacterOfPosition(sf.end).line + 1,
    symbols: [],
    imports: [],
    exportsFrom: [],
    calls: [],
    httpRequests: [],
    routes: [],
    publishes: [],
    subscribes: [],
    guards: [],
    constants: {},
    unsupported: [],
  };

  const diagnostics: readonly ts.Diagnostic[] = (sf as unknown as { parseDiagnostics?: ts.Diagnostic[] }).parseDiagnostics ?? [];
  for (const d of diagnostics) {
    const pos = sf.getLineAndCharacterOfPosition(d.start ?? 0);
    facts.parseErrors.push({
      line: pos.line + 1,
      column: pos.character + 1,
      message: ts.flattenDiagnosticMessageText(d.messageText, "\n"),
    });
  }

  const lineOf = (pos: number) => sf.getLineAndCharacterOfPosition(pos).line + 1;
  const startLine = (n: ts.Node) => lineOf(n.getStart(sf));
  const endLine = (n: ts.Node) => lineOf(n.getEnd());

  // ── Constant folding: top-level `const X = "..."` string values ──
  const constants = new Map<string, string>();
  for (const stmt of sf.statements) {
    if (!ts.isVariableStatement(stmt) || !(stmt.declarationList.flags & ts.NodeFlags.Const)) continue;
    const exported = isExported(stmt);
    for (const decl of stmt.declarationList.declarations) {
      if (!ts.isIdentifier(decl.name) || !decl.initializer) continue;
      const v = evalString(decl.initializer);
      if (v.kind === "literal") {
        constants.set(decl.name.text, v.value);
        if (exported) facts.constants[decl.name.text] = v.value;
      }
    }
  }

  function evalString(node: ts.Expression): ValueRef {
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
      return { kind: "literal", value: node.text, folded: false };
    }
    if (ts.isParenthesizedExpression(node)) return evalString(node.expression);
    if (ts.isAsExpression(node) || ts.isSatisfiesExpression(node)) return evalString(node.expression);
    if (ts.isIdentifier(node)) {
      if (constants.has(node.text)) return { kind: "literal", value: constants.get(node.text)!, folded: true };
      return { kind: "template", value: "{}", folded: false, holes: [node.text] };
    }
    if (ts.isTemplateExpression(node)) {
      let value = node.head.text;
      let folded = false;
      const holes: (string | null)[] = [];
      for (const span of node.templateSpans) {
        const inner = evalString(span.expression);
        if (inner.kind === "literal") {
          value += inner.value;
          folded = true;
        } else if (inner.kind === "template") {
          value += inner.value;
          holes.push(...inner.holes);
        } else {
          value += "{}";
          holes.push(null);
        }
        value += span.literal.text;
      }
      return holes.length ? { kind: "template", value, folded, holes } : { kind: "literal", value, folded: true };
    }
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.PlusToken) {
      const l = evalString(node.left);
      const r = evalString(node.right);
      if (l.kind === "dynamic" && r.kind === "dynamic") return { kind: "dynamic", text: collapse(node.getText(sf)).slice(0, 200) };
      const part = (v: ValueRef) => (v.kind === "dynamic" ? { value: "{}", holes: [null] } : { value: v.value, holes: v.kind === "template" ? v.holes : [] });
      const a = part(l);
      const b = part(r);
      const holes = [...a.holes, ...b.holes];
      return holes.length ? { kind: "template", value: a.value + b.value, folded: true, holes } : { kind: "literal", value: a.value + b.value, folded: true };
    }
    return { kind: "dynamic", text: collapse(node.getText(sf)).slice(0, 200) };
  }

  function docOf(node: ts.Node): { text: string; lines: [number, number] } | null {
    const jsDocs = (node as unknown as { jsDoc?: ts.JSDoc[] }).jsDoc;
    if (!jsDocs || jsDocs.length === 0) return null;
    const last = jsDocs[jsDocs.length - 1];
    const text = ts.getTextOfJSDocComment(last.comment)?.trim();
    if (!text) return null;
    return { text, lines: [startLine(last), endLine(last)] };
  }

  function isExported(node: ts.Node): boolean {
    const mods = ts.canHaveModifiers(node) ? ts.getModifiers(node) : undefined;
    return !!mods?.some((m) => m.kind === ts.SyntaxKind.ExportKeyword);
  }

  function decoratorsOf(node: ts.Node): { name: string; arg: string | null }[] {
    if (!ts.canHaveDecorators(node)) return [];
    const out: { name: string; arg: string | null }[] = [];
    for (const d of ts.getDecorators(node) ?? []) {
      const expr = d.expression;
      if (ts.isCallExpression(expr) && ts.isIdentifier(expr.expression)) {
        const first = expr.arguments[0];
        let arg: string | null = null;
        if (first) {
          const v = evalString(first);
          arg = v.kind === "dynamic" ? null : v.value;
          if (ts.isObjectLiteralExpression(first)) {
            for (const p of first.properties) {
              if (ts.isPropertyAssignment(p) && p.name.getText(sf) === "path") {
                const pv = evalString(p.initializer);
                arg = pv.kind === "dynamic" ? null : pv.value;
              }
            }
          }
        }
        out.push({ name: expr.expression.text, arg });
      } else if (ts.isIdentifier(expr)) {
        out.push({ name: expr.text, arg: null });
      }
    }
    return out;
  }

  function typeNamesOf(typeNode: ts.TypeNode | undefined): string[] {
    if (!typeNode) return [];
    const names: string[] = [];
    const visit = (n: ts.Node) => {
      if (ts.isTypeReferenceNode(n)) {
        const tn = n.typeName;
        names.push(ts.isIdentifier(tn) ? tn.text : tn.right.text);
      }
      ts.forEachChild(n, visit);
    };
    visit(typeNode);
    return names;
  }

  function paramTypes(fn: ts.SignatureDeclarationBase): string[] {
    return [...new Set(fn.parameters.flatMap((p) => typeNamesOf(p.type)))];
  }

  function signatureOf(fn: ts.SignatureDeclarationBase): string {
    return normalizeCode(`(${fn.parameters.map((p) => p.getText(sf)).join(",")})`);
  }

  function pushSymbol(s: Omit<ExtractedSymbol, "syntaxHash">, node: ts.Node) {
    facts.symbols.push({ ...s, syntaxHash: hash(normalizeCode(node.getText(sf))) });
  }

  function membersOf(members: ts.NodeArray<ts.ClassElement | ts.TypeElement>): { names: string[]; readonly: number } {
    const names: string[] = [];
    let ro = 0;
    for (const m of members) {
      if ((ts.isPropertyDeclaration(m) || ts.isPropertySignature(m)) && m.name) {
        names.push(m.name.getText(sf));
        const mods = ts.canHaveModifiers(m) ? ts.getModifiers(m) : undefined;
        if (mods?.some((x) => x.kind === ts.SyntaxKind.ReadonlyKeyword)) ro++;
      }
      if (ts.isConstructorDeclaration(m)) {
        for (const p of m.parameters) {
          const mods = ts.canHaveModifiers(p) ? ts.getModifiers(p) : undefined;
          if (mods?.some((x) => PARAM_PROPERTY_MODIFIERS.has(x.kind))) {
            names.push(p.name.getText(sf));
            if (mods.some((x) => x.kind === ts.SyntaxKind.ReadonlyKeyword)) ro++;
          }
        }
      }
    }
    return { names, readonly: ro };
  }

  // ── Main walk. `scope` is the qualified name of the enclosing symbol. ──
  const MODULE = "<module>";
  facts.symbols.push({
    kind: "module",
    name: MODULE,
    qualifiedName: MODULE,
    startLine: 1,
    endLine: facts.lineCount,
    exported: false,
    doc: null,
    docLines: null,
    signature: null,
    syntaxHash: hash("module"),
  });

  let inlineCounter = new Map<string, number>();
  function inlineName(base: string): string {
    const n = (inlineCounter.get(base) ?? 0) + 1;
    inlineCounter.set(base, n);
    return n === 1 ? base : `${base}#${n}`;
  }

  function handlerArg(arg: ts.Expression | undefined, label: string, scope: string, cls: string | null) {
    if (!arg) return { kind: "none" as const };
    if (ts.isIdentifier(arg)) return { kind: "ref" as const, name: arg.text };
    if (ts.isPropertyAccessExpression(arg) && arg.expression.kind === ts.SyntaxKind.ThisKeyword && cls) {
      return { kind: "ref" as const, name: `${cls}.${arg.name.text}` };
    }
    if (ts.isArrowFunction(arg) || ts.isFunctionExpression(arg)) {
      const qn = inlineName(label);
      pushSymbol(
        {
          kind: "handler",
          name: label,
          qualifiedName: qn,
          startLine: startLine(arg),
          endLine: endLine(arg),
          exported: false,
          doc: null,
          docLines: null,
          signature: signatureOf(arg),
          paramTypes: paramTypes(arg),
        },
        arg,
      );
      walkFunctionBody(arg, qn, cls);
      return { kind: "inline" as const, qualifiedName: qn };
    }
    // e.g. handler wrapped in a call: asyncHandler(fn)
    if (ts.isCallExpression(arg)) {
      const last = arg.arguments[arg.arguments.length - 1];
      if (last && (ts.isIdentifier(last) || ts.isArrowFunction(last) || ts.isFunctionExpression(last))) {
        return handlerArg(last, label, scope, cls);
      }
    }
    return { kind: "none" as const };
  }

  function receiverName(expr: ts.Expression): string | null {
    if (ts.isIdentifier(expr)) return expr.text;
    if (ts.isPropertyAccessExpression(expr)) return expr.name.text; // this.bus / deps.bus
    return null;
  }

  function visitCall(call: ts.CallExpression, scope: string, cls: string | null): boolean {
    const callee = call.expression;
    const line = startLine(call);
    const eLine = endLine(call);

    // fetch(url, init)
    if (ts.isIdentifier(callee) && options.httpClients.includes(callee.text) && call.arguments[0]) {
      let method: string | null = "GET";
      const init = call.arguments[1];
      if (init && ts.isObjectLiteralExpression(init)) {
        for (const p of init.properties) {
          if (ts.isPropertyAssignment(p) && p.name.getText(sf) === "method") {
            const v = evalString(p.initializer);
            method = v.kind === "literal" ? v.value.toUpperCase() : null;
          }
        }
      } else if (init) {
        method = null;
      }
      facts.httpRequests.push({ from: scope, client: callee.text, method, url: evalString(call.arguments[0]), line, endLine: eLine });
      return true;
    }

    if (ts.isPropertyAccessExpression(callee)) {
      const method = callee.name.text;
      const recv = receiverName(callee.expression);

      // axios.get(url) / http.post(url)
      if (recv && options.httpClientObjects.test(recv) && HTTP_METHODS.has(method) && method !== "all" && call.arguments[0]) {
        facts.httpRequests.push({
          from: scope,
          client: recv,
          method: method.toUpperCase(),
          url: evalString(call.arguments[0]),
          line,
          endLine: eLine,
        });
        return true;
      }

      // router.post("/path", ...handlers)
      if (recv && options.routerReceivers.test(recv) && HTTP_METHODS.has(method) && call.arguments.length >= 2) {
        const path = evalString(call.arguments[0]);
        const label = `${method.toUpperCase()} ${path.kind === "dynamic" ? "?" : path.value}`;
        const handler = handlerArg(call.arguments[call.arguments.length - 1], label, scope, cls);
        facts.routes.push({
          from: scope,
          receiver: recv,
          method: method.toUpperCase(),
          path,
          handler,
          line,
          endLine: eLine,
          adapter: "router",
        });
        // Walk middleware args (not the handler again) for nested calls.
        for (const a of call.arguments.slice(1, -1)) walk(a, scope, cls);
        return true;
      }

      // bus.publish("topic", payload)
      if (recv && options.eventReceivers.test(recv) && PUBLISH_METHODS.has(method) && call.arguments[0]) {
        facts.publishes.push({ from: scope, receiver: recv, topic: evalString(call.arguments[0]), line, endLine: eLine });
        for (const a of call.arguments.slice(1)) walk(a, scope, cls);
        return true;
      }

      // bus.subscribe("topic", handler)
      if (recv && options.eventReceivers.test(recv) && SUBSCRIBE_METHODS.has(method) && call.arguments[0]) {
        const topic = evalString(call.arguments[0]);
        const label = `on ${topic.kind === "dynamic" ? "?" : topic.value}`;
        const handler = handlerArg(call.arguments[1], label, scope, cls);
        facts.subscribes.push({ from: scope, receiver: recv, topic, handler, line, endLine: eLine });
        return true;
      }
    }

    // assert(cond, msg) / invariant(cond, msg)
    if (ts.isIdentifier(callee) && (callee.text === "assert" || callee.text === "invariant") && call.arguments[0]) {
      const cond = collapse(call.arguments[0].getText(sf));
      const msgArg = call.arguments[1];
      const msg = msgArg ? evalString(msgArg) : null;
      const rejectWhen = negate(cond);
      facts.guards.push({
        function: scope,
        rejectWhen,
        throws: collapse(call.getText(sf)),
        message: msg && msg.kind !== "dynamic" ? msg.value : null,
        line,
        endLine: eLine,
        conditionLine: line,
        method: "assertion",
        syntaxHash: hash("assert", normalizeCode(rejectWhen)),
      });
    }

    // Plain code calls (for the static call graph).
    if (ts.isIdentifier(callee)) {
      facts.calls.push({ from: scope, callee: { kind: "id", name: callee.text }, line });
    } else if (ts.isPropertyAccessExpression(callee)) {
      if (callee.expression.kind === ts.SyntaxKind.ThisKeyword) {
        facts.calls.push({ from: scope, callee: { kind: "this", name: callee.name.text }, line });
      } else if (ts.isIdentifier(callee.expression)) {
        facts.calls.push({ from: scope, callee: { kind: "member", object: callee.expression.text, name: callee.name.text }, line });
      }
    }
    return false;
  }

  function negate(cond: string): string {
    if (/^!\(.*\)$/.test(cond)) return cond.slice(2, -1);
    if (/^![\w.$]+$/.test(cond)) return cond.slice(1);
    if (/^[\w.$]+$/.test(cond)) return `!${cond}`;
    return `!(${cond})`;
  }

  function visitIf(stmt: ts.IfStatement, scope: string) {
    if (stmt.elseStatement) return;
    let thrown: ts.ThrowStatement | null = null;
    if (ts.isThrowStatement(stmt.thenStatement)) thrown = stmt.thenStatement;
    else if (ts.isBlock(stmt.thenStatement) && stmt.thenStatement.statements.length === 1 && ts.isThrowStatement(stmt.thenStatement.statements[0])) {
      thrown = stmt.thenStatement.statements[0] as ts.ThrowStatement;
    }
    if (!thrown) return;
    const rejectWhen = collapse(stmt.expression.getText(sf));
    let message: string | null = null;
    const ex = thrown.expression;
    if (ex && (ts.isNewExpression(ex) || ts.isCallExpression(ex)) && ex.arguments?.[0]) {
      const v = evalString(ex.arguments[0]);
      if (v.kind !== "dynamic") message = v.value;
    }
    const throwsText = ex ? collapse(ex.getText(sf)) : "";
    facts.guards.push({
      function: scope,
      rejectWhen,
      throws: throwsText,
      message,
      line: startLine(stmt),
      endLine: endLine(stmt),
      conditionLine: startLine(stmt.expression),
      method: "guard-clause",
      syntaxHash: hash("guard", normalizeCode(rejectWhen), normalizeCode(throwsText)),
    });
  }

  function walkFunctionBody(fn: ts.SignatureDeclarationBase & { body?: ts.Node }, scope: string, cls: string | null) {
    if (fn.body) walk(fn.body, scope, cls);
  }

  function declareFunction(name: string, qn: string, fn: ts.SignatureDeclarationBase & { body?: ts.Node }, holder: ts.Node, exported: boolean, kind: SymbolKind, cls: string | null) {
    const doc = docOf(holder);
    const existing = facts.symbols.find((s) => s.qualifiedName === qn && s.kind === kind);
    if (existing) {
      // Overloads: one symbol spanning all declarations; signature from the implementation.
      existing.startLine = Math.min(existing.startLine, startLine(holder));
      existing.endLine = Math.max(existing.endLine, endLine(holder));
      if (fn.body) existing.signature = signatureOf(fn);
    } else {
      pushSymbol(
        {
          kind,
          name,
          qualifiedName: qn,
          startLine: startLine(holder),
          endLine: endLine(holder),
          exported,
          doc: doc?.text ?? null,
          docLines: doc?.lines ?? null,
          signature: signatureOf(fn),
          paramTypes: paramTypes(fn),
          decorators: decoratorsOf(holder),
        },
        holder,
      );
    }
    walkFunctionBody(fn, qn, cls);
  }

  function walk(node: ts.Node, scope: string, cls: string | null): void {
    if (ts.isFunctionDeclaration(node) && node.name) {
      const qn = scope === MODULE ? node.name.text : `${scope}.${node.name.text}`;
      declareFunction(node.name.text, qn, node, node, isExported(node) || hasDefaultExport(node), "function", cls);
      return;
    }
    if (ts.isVariableStatement(node)) {
      const exported = isExported(node);
      for (const decl of node.declarationList.declarations) {
        const init = decl.initializer;
        if (ts.isIdentifier(decl.name) && init && (ts.isArrowFunction(init) || ts.isFunctionExpression(init))) {
          const qn = scope === MODULE ? decl.name.text : `${scope}.${decl.name.text}`;
          declareFunction(decl.name.text, qn, init, node, exported, "function", cls);
        } else if (init) {
          walk(init, scope, cls);
        }
      }
      return;
    }
    if (ts.isClassDeclaration(node) && node.name) {
      const name = node.name.text;
      const doc = docOf(node);
      const m = membersOf(node.members);
      pushSymbol(
        {
          kind: "class",
          name,
          qualifiedName: name,
          startLine: startLine(node),
          endLine: endLine(node),
          exported: isExported(node),
          doc: doc?.text ?? null,
          docLines: doc?.lines ?? null,
          signature: null,
          members: m.names,
          readonlyMembers: m.readonly,
          decorators: decoratorsOf(node),
        },
        node,
      );
      for (const member of node.members) {
        if ((ts.isMethodDeclaration(member) || ts.isGetAccessor(member)) && member.name && ts.isIdentifier(member.name)) {
          declareFunction(member.name.text, `${name}.${member.name.text}`, member, member, isExported(node), "method", name);
        } else if (ts.isPropertyDeclaration(member) && member.name && ts.isIdentifier(member.name) && member.initializer && (ts.isArrowFunction(member.initializer) || ts.isFunctionExpression(member.initializer))) {
          declareFunction(member.name.text, `${name}.${member.name.text}`, member.initializer, member, isExported(node), "method", name);
        } else if (ts.isConstructorDeclaration(member) && member.body) {
          walk(member.body, `${name}.constructor`, name);
        }
      }
      return;
    }
    if (ts.isInterfaceDeclaration(node) || ts.isTypeAliasDeclaration(node) || ts.isEnumDeclaration(node)) {
      const name = node.name.text;
      const doc = docOf(node);
      let members: { names: string[]; readonly: number } | undefined;
      if (ts.isInterfaceDeclaration(node)) members = membersOf(node.members);
      if (ts.isTypeAliasDeclaration(node) && ts.isTypeLiteralNode(node.type)) members = membersOf(node.type.members);
      pushSymbol(
        {
          kind: ts.isInterfaceDeclaration(node) ? "interface" : ts.isEnumDeclaration(node) ? "enum" : "type",
          name,
          qualifiedName: name,
          startLine: startLine(node),
          endLine: endLine(node),
          exported: isExported(node),
          doc: doc?.text ?? null,
          docLines: doc?.lines ?? null,
          signature: null,
          members: members?.names,
          readonlyMembers: members?.readonly,
        },
        node,
      );
      return;
    }
    if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
      const from = node.moduleSpecifier.text;
      const clause = node.importClause;
      if (clause?.name) facts.imports.push({ local: clause.name.text, imported: "default", from });
      const nb = clause?.namedBindings;
      if (nb && ts.isNamespaceImport(nb)) facts.imports.push({ local: nb.name.text, imported: "*", from });
      if (nb && ts.isNamedImports(nb)) {
        for (const el of nb.elements) facts.imports.push({ local: el.name.text, imported: (el.propertyName ?? el.name).text, from });
      }
      return;
    }
    if (ts.isExportDeclaration(node) && node.moduleSpecifier && ts.isStringLiteral(node.moduleSpecifier)) {
      const from = node.moduleSpecifier.text;
      if (node.exportClause && ts.isNamedExports(node.exportClause)) {
        for (const el of node.exportClause.elements) {
          facts.exportsFrom.push({ name: el.name.text, imported: (el.propertyName ?? el.name).text, from });
        }
      } else {
        facts.exportsFrom.push({ name: "*", imported: "*", from });
      }
      return;
    }
    if (ts.isIfStatement(node)) visitIf(node, scope);
    if (ts.isCallExpression(node)) {
      const consumed = visitCall(node, scope, cls);
      if (consumed) return;
    }
    if (ts.isNewExpression(node) && ts.isIdentifier(node.expression)) {
      facts.calls.push({ from: scope, callee: { kind: "id", name: node.expression.text }, line: startLine(node) });
    }
    if (ts.isArrowFunction(node) || ts.isFunctionExpression(node)) {
      // Anonymous callbacks belong to the enclosing symbol.
      ts.forEachChild(node, (c) => walk(c, scope, cls));
      return;
    }
    ts.forEachChild(node, (c) => walk(c, scope, cls));
  }

  function hasDefaultExport(node: ts.Node): boolean {
    const mods = ts.canHaveModifiers(node) ? ts.getModifiers(node) : undefined;
    return !!mods?.some((m) => m.kind === ts.SyntaxKind.DefaultKeyword);
  }

  for (const stmt of sf.statements) walk(stmt, MODULE, null);

  // ── NestJS-style controllers: @Controller("orders") + @Post("confirm") ──
  for (const cls of facts.symbols.filter((s) => s.kind === "class")) {
    const ctrl = cls.decorators?.find((d) => d.name === "Controller");
    if (!ctrl) continue;
    for (const m of facts.symbols.filter((s) => s.kind === "method" && s.qualifiedName.startsWith(cls.name + "."))) {
      for (const d of m.decorators ?? []) {
        const httpMethod = NEST_METHODS[d.name];
        if (!httpMethod) continue;
        const path = joinPath(ctrl.arg ?? "", d.arg ?? "");
        facts.routes.push({
          from: m.qualifiedName,
          receiver: cls.name,
          method: httpMethod,
          path: { kind: "literal", value: path, folded: false },
          handler: { kind: "ref", name: m.qualifiedName },
          line: m.startLine,
          endLine: m.startLine,
          adapter: "nestjs",
        });
      }
    }
  }

  facts.symbols.sort((a, b) => a.startLine - b.startLine || a.qualifiedName.localeCompare(b.qualifiedName));
  return facts;
}

function collapse(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

export function joinPath(prefix: string, path: string): string {
  const parts = [prefix, path].map((p) => p.replace(/^\/+|\/+$/g, "")).filter(Boolean);
  return "/" + parts.join("/");
}
