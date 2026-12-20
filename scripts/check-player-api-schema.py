#!/usr/bin/env python3
"""The backend's liascape-player adapter (src/backend/Player/*.cs) against the player's command-API schema
(docs/player/api.schema.json, generated from src/player/src/api/schema.rs).

The adapter reads replies and events as JsonElement and sends Dictionary args, so its "fields" are string literals.
Each one must exist in the schema with a type the code's own check expects:
  - every verb it calls (`Call("verb"`, `TryCall(`, `cmd = "verb"`) exists;
  - every literal args key it sends to a verb is one of that verb's args, a literal value of the arg's type;
  - every literal get/set/animate path names a property of its node kind (`player.`, `out:`, `lay:`, `srcs:`, `cur:`,
    `prog:`, a const `Id`), a literal set value of the property's type;
  - the program node's props (`Props(Spec)`, `SetProps(…)`) and items (`ItemsJson`) exist with the Spec record's types;
  - every property it reads (`GetProperty("k")`, `TryGetProperty("k", …)`, `Str(e, "k")`, `Prop(e, "k")`, `Num("k")`)
    exists somewhere in the schema with the type the read checks (`ValueKind == JsonValueKind.X`, `.GetString()`,
    the helper's own type), and read straight off a verb's reply, exists in that verb's result;
  - every string compared against such a read (`Str(x, "phase") is "armed" or "switching"`) is one of the values the
    schema allows for that property where it is an enum.
LiascapePlayerSelfTest.cs is left out: it is an end-to-end run against a live player, reading probes' internals, and
fails on its own when one changes.

Usage: check-player-api-schema.py [--schema FILE] [--src DIR]    (exit 0 = clean, 1 = findings, 2 = no schema)
"""
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SKIP_FILES = {'LiascapePlayerSelfTest.cs'}
# A literal the code reads that is not the player's JSON, with why: none today. ("name": "reason")
NOT_PLAYER_JSON = {}

KIND_TYPES = {'String': 'string', 'Number': 'number', 'True': 'boolean', 'False': 'boolean', 'Object': 'object',
              'Array': 'array', 'Null': 'null'}
GETTER_TYPES = {'GetString': 'string', 'GetInt32': 'number', 'GetInt64': 'number', 'GetDouble': 'number',
                'TryGetInt64': 'number', 'TryGetInt32': 'number', 'TryGetDouble': 'number', 'GetBoolean': 'boolean',
                'EnumerateArray': 'array', 'EnumerateObject': 'object', 'GetArrayLength': 'array'}
HELPER_TYPES = {'Str': 'string', 'Prop': 'string', 'Num': 'number'}
CS_TYPES = {'string': 'string', 'long': 'number', 'int': 'number', 'double': 'number', 'bool': 'boolean'}


def arg(name, default):
    if name in sys.argv:
        return sys.argv[sys.argv.index(name) + 1]
    return default


class Schema:
    def __init__(self, doc):
        self.doc = doc
        self.defs = doc.get('$defs', {})
        self.types = {}   # property name -> set of JSON types ('any' = undescribed)
        self.enums = {}   # property name -> set of allowed string values, where an occurrence is an enum/const
        self._walk(doc, set())

    def resolve(self, s):
        seen = 0
        while isinstance(s, dict) and '$ref' in s and seen < 32:
            s = self.defs.get(s['$ref'].rsplit('/', 1)[-1], {})
            seen += 1
        return s

    def types_of(self, s, depth=0):
        s = self.resolve(s)
        if s is True or s == {} or depth > 16:
            return {'any'}
        if not isinstance(s, dict):
            return set()
        out = set()
        t = s.get('type')
        if isinstance(t, str):
            out.add(t)
        elif isinstance(t, list):
            out.update(t)
        for key in ('const',):
            if key in s:
                out.add(json_type(s[key]))
        if 'enum' in s:
            out.update(json_type(v) for v in s['enum'])
        for key in ('anyOf', 'oneOf', 'allOf'):
            for sub in s.get(key, []):
                out |= self.types_of(sub, depth + 1)
        if not out:
            out.add('any')
        if 'integer' in out:
            out.add('number')
        return out

    def enum_of(self, s, depth=0):
        """The string values an enum/const schema allows, or None where any string goes."""
        s = self.resolve(s)
        if not isinstance(s, dict) or depth > 16:
            return None
        if 'const' in s:
            return {s['const']}
        if 'enum' in s:
            return set(s['enum'])
        subs = s.get('anyOf', []) + s.get('oneOf', [])
        if subs:
            vals = set()
            for sub in subs:
                sub_r = self.resolve(sub)
                if isinstance(sub_r, dict) and sub_r.get('type') == 'null':
                    continue
                e = self.enum_of(sub, depth + 1)
                if e is None:
                    return None
                vals |= e
            return vals or None
        return None

    def _walk(self, s, seen):
        if isinstance(s, list):
            for x in s:
                self._walk(x, seen)
            return
        if not isinstance(s, dict):
            return
        if id(s) in seen:
            return
        seen.add(id(s))
        for name, sub in (s.get('properties') or {}).items():
            self.types.setdefault(name, set()).update(self.types_of(sub))
            e = self.enum_of(sub)
            if e is not None:
                self.enums.setdefault(name, set()).update(e)
        for v in s.values():
            self._walk(v, seen)

    def object_props(self, s):
        s = self.resolve(s)
        if not isinstance(s, dict):
            return {}
        props = dict(s.get('properties') or {})
        for key in ('anyOf', 'oneOf', 'allOf'):
            for sub in s.get(key, []):
                props.update(self.object_props(sub))
        return props


def json_type(v):
    if isinstance(v, bool):
        return 'boolean'
    if isinstance(v, (int, float)):
        return 'number'
    if isinstance(v, str):
        return 'string'
    if v is None:
        return 'null'
    return 'object' if isinstance(v, dict) else 'array'


def literal_type(expr):
    e = expr.strip()
    if e in ('true', 'false'):
        return 'boolean'
    if e == 'null':
        return 'null'
    if re.fullmatch(r'-?\d+(\.\d+)?([dDfFmMlLuU]|[uU][lL]|[lL][uU])?', e) or e.startswith('(double)') or e.startswith('(long)'):
        return 'number'
    if re.fullmatch(r'"[^"{}]*"', e):
        return 'string'
    return None


def skip_string(src, i):
    """Index just past the C# string literal starting at src[i] (`"`, `$"`, `@"`), else i."""
    j = i
    verbatim = False
    while j < len(src) and src[j] in '$@':
        verbatim = verbatim or src[j] == '@'
        j += 1
    if j >= len(src) or src[j] != '"':
        return i
    j += 1
    while j < len(src):
        c = src[j]
        if c == '\\' and not verbatim:
            j += 2
            continue
        if c == '"':
            if verbatim and j + 1 < len(src) and src[j + 1] == '"':
                j += 2
                continue
            return j + 1
        j += 1
    return j


def balanced(src, i, open_c, close_c):
    """The text between src[i] (== open_c) and its matching close_c, strings skipped."""
    depth = 0
    j = i
    while j < len(src):
        c = src[j]
        if c in '"$@':
            k = skip_string(src, j)
            if k != j:
                j = k
                continue
        if c == open_c:
            depth += 1
        elif c == close_c:
            depth -= 1
            if depth == 0:
                return src[i + 1:j]
        j += 1
    return src[i + 1:]


def split_top(text, generics=False):
    """Split at top-level commas (strings, (), [], {} respected; <> too with `generics`, never where a `=>` can be)."""
    opens, closes = ('([{<', ')]}>') if generics else ('([{', ')]}')
    parts, depth, cur, j = [], 0, [], 0
    while j < len(text):
        c = text[j]
        if c in '"$@':
            k = skip_string(text, j)
            if k != j:
                cur.append(text[j:k])
                j = k
                continue
        if c in opens:
            depth += 1
        elif c in closes:
            depth -= 1
        if c == ',' and depth == 0:
            parts.append(''.join(cur))
            cur = []
        else:
            cur.append(c)
        j += 1
    if ''.join(cur).strip():
        parts.append(''.join(cur))
    return parts


def dict_entries(init):
    """`["k"] = v` entries of a Dictionary initializer body → [(key, value)]."""
    out = []
    for part in split_top(init):
        m = re.match(r'\s*\["([A-Za-z0-9_.:]+)"\]\s*=\s*(.*)$', part, re.S)
        if m:
            out.append((m.group(1), m.group(2).strip()))
    return out


def anon_entries(init):
    """`k = v` entries of an anonymous-object initializer body → [(key, value or None for a bare `k`)]."""
    out = []
    for part in split_top(init):
        m = re.match(r'\s*(\w+)\s*(?:=\s*(.*))?$', part, re.S)
        if m:
            out.append((m.group(1), m.group(2).strip() if m.group(2) else None))
    return out


def strip_comments(src):
    """The source with `//` and `/* */` comments blanked (newlines kept, so positions and lines stay)."""
    out, i = [], 0
    while i < len(src):
        c = src[i]
        if c in '"$@':
            k = skip_string(src, i)
            if k != i:
                out.append(src[i:k])
                i = k
                continue
        if src.startswith('//', i):
            j = src.find('\n', i)
            j = len(src) if j < 0 else j
            out.append(' ' * (j - i))
            i = j
            continue
        if src.startswith('/*', i):
            j = src.find('*/', i + 2)
            j = len(src) if j < 0 else j + 2
            out.append(re.sub(r'[^\n]', ' ', src[i:j]))
            i = j
            continue
        out.append(c)
        i += 1
    return ''.join(out)


def line_of(src, i):
    return src.count('\n', 0, i) + 1


def main():
    schema_path = arg('--schema', os.path.join(ROOT, 'docs/player/api.schema.json'))
    src_dir = arg('--src', os.path.join(ROOT, 'src/backend/Player'))
    if not os.path.isfile(schema_path):
        print(f'no schema at {schema_path}: generate it with `LIASCAPE_WRITE_API_SCHEMA=1 bash scripts/test-player.sh '
              f"-E 'test(=api_schema_is_current)'`")
        return 2
    with open(schema_path) as f:
        sch = Schema(json.load(f))
    verbs = sch.doc.get('verbs', {})
    node_props = {k: sch.object_props(v) for k, v in sch.doc.get('props', {}).items()}
    findings = []
    counts = {'verbs': 0, 'args': 0, 'paths': 0, 'program props': 0, 'reads': 0, 'reply reads': 0, 'compares': 0}

    def bad(fn, src, i, msg):
        findings.append(f'{fn}:{line_of(src, i)}: {msg}')

    def type_ok(want, allowed):
        return 'any' in allowed or want in allowed or (want == 'number' and 'integer' in allowed)

    def verbs_matching(name):
        if name.endswith('.'):
            return [v for v in verbs if v.startswith(name)]
        return [name] if name in verbs else []

    files = sorted(f for f in os.listdir(src_dir) if f.endswith('.cs') and f not in SKIP_FILES)
    for fn in files:
        with open(os.path.join(src_dir, fn)) as f:
            src = strip_comments(f.read())
        consts = dict(re.findall(r'const string (\w+) = "([^"]*)"', src))

        # ---- verbs and their args
        anon = []   # (pos, verb or prefix, [(key, value)]) of `cmd = "verb", args = new { … }`
        calls = []  # (pos, verb or prefix, args text or None, args identifier or None)
        for m in re.finditer(r'\b(?:Call|TryCall)\(\s*"([a-z_.]+)"\s*(\+\s*\w+\s*)?', src):
            name = m.group(1)
            if m.group(2) and not name.endswith('.'):
                name += '.'
            rest = src[m.end():]
            a = re.match(r'\s*,\s*new Dictionary<string, object\?>\s*(?:\(\))?\s*\{', rest)
            ident = re.match(r'\s*,\s*([A-Za-z_]\w*)\s*[,)]', rest)
            text = balanced(src, m.end() + a.end() - 1, '{', '}') if a else None
            calls.append((m.start(), name, text, ident.group(1) if ident and ident.group(1) != 'null' else None))
        for m in re.finditer(r'\bcmd\s*=\s*"([a-z_.]+)"\s*,\s*args\s*=\s*new\s*\{', src):
            anon.append((m.start(), m.group(1), anon_entries(balanced(src, m.end() - 1, '{', '}'))))
        def check_args(pos, name, matching, entries, complete):
            argdefs = [sch.object_props(verbs[v]['args']) for v in matching]
            for key, value in entries:
                counts['args'] += 1
                if not any(key in a for a in argdefs):
                    bad(fn, src, pos, f'`{name}` takes no arg `{key}` ({", ".join(sorted(argdefs[0])) or "none"})')
                    continue
                lt = literal_type(value) if value else None
                if lt:
                    allowed = set().union(*(sch.types_of(a[key]) for a in argdefs if key in a))
                    if not type_ok(lt, allowed):
                        bad(fn, src, pos, f'`{name}`.{key} is {"/".join(sorted(allowed))}, sent {lt} `{value}`')
            if complete and len(matching) == 1:
                have = {k for k, _ in entries}
                for req in sch.resolve(verbs[matching[0]]['args']).get('required', []):
                    if req not in have:
                        bad(fn, src, pos, f'`{name}` is sent without its required arg `{req}`')

        for pos, name, entries in anon:
            counts['verbs'] += 1
            matching = verbs_matching(name)
            if not matching:
                bad(fn, src, pos, f'calls `{name}`, which the player has no verb for')
                continue
            check_args(pos, name, matching, entries, True)
        for pos, name, text, ident in calls:
            counts['verbs'] += 1
            matching = verbs_matching(name)
            if not matching:
                bad(fn, src, pos, f'calls `{name}`, which the player has no verb for')
                continue
            entries = dict_entries(text) if text is not None else []
            if text is None and ident:
                # args built earlier: `ident = new Dictionary<…> { … }` and `ident["k"] = …` before the call
                before = src[:pos]
                d = None
                for dm in re.finditer(r'\b' + re.escape(ident) + r'\s*=\s*new Dictionary<string, object\?>\s*(?:\(\))?\s*\{', before):
                    d = dm
                if d and line_of(src, pos) - line_of(src, d.start()) <= 60:
                    entries = dict_entries(balanced(src, d.end() - 1, '{', '}'))
                    entries += [(k, v) for k, v in re.findall(r'\b' + re.escape(ident) + r'\["([a-z_.]+)"\]\s*=\s*([^;]+);',
                                                             src[d.end():pos])]
            check_args(pos, name, matching, entries, text is not None)
            # a literal path: its node kind's property, and a literal set value's type
            path = dict(entries).get('path')
            if path is None or name not in ('get', 'set', 'animate'):
                continue
            pm = re.fullmatch(r'\$?"([^"]*)"', path.strip())
            if not pm:
                continue
            p = pm.group(1)
            for cname, cval in consts.items():
                p = p.replace('{' + cname + '}', cval)
            # the node ends at the first dot outside an interpolation: `lay:{x.Connector}:main.fit` is layer `fit`
            dot = re.search(r'\.(?![^{]*\})', p)
            node, prop = (p[:dot.start()], p[dot.end():]) if dot else (p, '')
            kind = ('player' if node == 'player' else 'output' if node.startswith('out:') else
                    'layer' if node.startswith('lay:') else 'source' if node.startswith(('srcs:', 'cur:')) else
                    'program' if node.startswith('prog:') else None)
            if kind is None or not prop or '{' in prop:
                continue
            counts['paths'] += 1
            props = node_props.get(kind, {})
            if prop not in props:
                bad(fn, src, pos, f'`{name} {p}`: a {kind} has no property `{prop}`')
                continue
            value = dict(entries).get('value' if name == 'set' else 'to')
            lt = literal_type(value) if value else None
            allowed = sch.types_of(props[prop])
            if lt and not type_ok(lt, allowed):
                bad(fn, src, pos, f'`{p}` is {"/".join(sorted(allowed))}, {name} sends {lt} `{value}`')
            if name == 'animate' and not type_ok('number', allowed):
                bad(fn, src, pos, f'`{p}` is {"/".join(sorted(allowed))}: only numbers animate')

        # ---- the program node's props and items, typed from the Spec record
        spec = re.search(r'record Spec\(([^;]*?)\);', src, re.S)
        spec_types = {}
        if spec:
            for part in split_top(re.sub(r'/\*.*?\*/', '', spec.group(1), flags=re.S), generics=True):
                tm = re.match(r'\s*([\w<>?, ]+?)\s+(\w+)\s*$', part)
                if tm:
                    t = tm.group(1).strip().rstrip('?')
                    spec_types[tm.group(2)] = (CS_TYPES.get(t) or ('object' if t.startswith('Dictionary') else
                                                                   'array' if t.startswith('List') else None))
        for m in re.finditer(r'Props\(Spec spec\)\s*=>\s*\[|SetProps\("[^"]*",\s*\[', src):
            body = balanced(src, m.end() - 1, '[', ']')
            for tm in re.finditer(r'\("([a-z_]+)",\s*([^()]*(?:\([^()]*\)[^()]*)*)\)', body):
                prop, value = tm.group(1), tm.group(2).strip()
                counts['program props'] += 1
                props = node_props.get('program', {})
                if prop not in props:
                    bad(fn, src, m.start(), f'a program has no property `{prop}`')
                    continue
                vm = re.fullmatch(r'spec\.(\w+)', value)
                lt = (literal_type(value) or (spec_types.get(vm.group(1)) if vm else None)
                      or ('array' if value.startswith('ItemsJson(') else None))
                allowed = sch.types_of(props[prop])
                if lt and not type_ok(lt, allowed):
                    bad(fn, src, m.start(), f'program.{prop} is {"/".join(sorted(allowed))}, sent {lt} `{value}`')
        for m in re.finditer(r'ItemsJson\([^)]*\)\s*=>[^{]*new Dictionary<string, object\?>\s*\{', src):
            item = sch.object_props(sch.defs.get('ProgramItem', {}))
            for key, value in dict_entries(balanced(src, m.end() - 1, '{', '}')):
                counts['program props'] += 1
                if key not in item:
                    bad(fn, src, m.start(), f'a program item has no field `{key}` ({", ".join(sorted(item))})')
                    continue
                lt = literal_type(value)
                allowed = sch.types_of(item[key])
                if lt and not type_ok(lt, allowed):
                    bad(fn, src, m.start(), f'program item `{key}` is {"/".join(sorted(allowed))}, sent {lt} `{value}`')

        # ---- reads
        reply_vars = []  # (line, var, verb)
        for m in re.finditer(r'\b(\w+)\s*=\s*(?:\w+\.)?(?:Call|TryCall)\(\s*"([a-z_.]+)"\s*(\+\s*\w+)?', src):
            reply_vars.append((line_of(src, m.start()), m.group(1), m.group(2) + ('.' if m.group(3) and not m.group(2).endswith('.') else '')))

        def reply_verb(var, line):
            best = None
            for ln, v, verb in reply_vars:
                if v == var and ln <= line and line - ln <= 60:
                    best = verb
            return best

        reads = []  # (pos, name, owner expression or None, expected type or None)
        for m in re.finditer(r'(\w+(?:\.Value)?|\))\s*\.\s*TryGetProperty\(\s*"([A-Za-z0-9_.]+)"\s*,\s*out\s+(?:(?:var|JsonElement)\s+(\w+)|_)\s*\)', src):
            tail = src[m.end():m.end() + 160]
            kinds = []
            if m.group(3) is None:
                reads.append((m.start(2), m.group(2), m.group(1), []))
                continue
            vk = re.search(r'\b' + re.escape(m.group(3)) + r'\.ValueKind\s*(?:==|!=|is)\s*(?:not\s*)?\(?\s*((?:JsonValueKind\.\w+\s*(?:or\s*)?)+)', tail)
            if vk:
                kinds = [KIND_TYPES.get(k) for k in re.findall(r'JsonValueKind\.(\w+)', vk.group(1))]
            g = re.search(r'\b' + re.escape(m.group(3)) + r'\.(' + '|'.join(GETTER_TYPES) + r')\(', tail)
            if not kinds and g:
                kinds = [GETTER_TYPES[g.group(1)]]
            reads.append((m.start(2), m.group(2), m.group(1), [k for k in kinds if k]))
        for m in re.finditer(r'(\w+|\))\s*\.\s*GetProperty\(\s*"([A-Za-z0-9_.]+)"\s*\)(\s*\.\s*(\w+))?', src):
            t = GETTER_TYPES.get(m.group(4) or '')
            if not t and m.group(4) == 'ValueKind':
                vk = re.match(r'\s*(?:==|!=|is)\s*(?:not\s*)?\(?\s*JsonValueKind\.(\w+)', src[m.end():])
                t = KIND_TYPES.get(vk.group(1)) if vk else None
            reads.append((m.start(2), m.group(2), m.group(1), [t] if t else []))
        for m in re.finditer(r'\b(Str|Prop|Num)\(\s*(?:(\w+(?:\.\w+)?)\s*,\s*)?"([A-Za-z0-9_.]+)"\s*\)', src):
            reads.append((m.start(3), m.group(3), m.group(2), [HELPER_TYPES[m.group(1)]]))

        for pos, name, owner, kinds in reads:
            counts['reads'] += 1
            if name in NOT_PLAYER_JSON:
                continue
            allowed = sch.types.get(name)
            if allowed is None:
                bad(fn, src, pos, f'reads `{name}`, which the player never sends')
                continue
            if kinds and not any(type_ok(k, allowed) for k in kinds):
                bad(fn, src, pos, f'reads `{name}` as {"/".join(kinds)}; the player sends {"/".join(sorted(allowed))}')
            if owner and owner not in (')',):
                verb = reply_verb(owner.split('.')[0], line_of(src, pos))
                described = [v for v in verbs_matching(verb or '') if sch.types_of(verbs[v]['result']) != {'any'}]
                if verb and described:
                    counts['reply reads'] += 1
                    results = [sch.object_props(verbs[v]['result']) for v in described]
                    if not any(name in r for r in results):
                        bad(fn, src, pos, f'reads `{name}` off `{verb}`\'s reply, which has no such field')
                    elif kinds:
                        own = set().union(*(sch.types_of(r[name]) for r in results if name in r))
                        if not any(type_ok(k, own) for k in kinds):
                            bad(fn, src, pos, f'reads `{name}` off `{verb}`\'s reply as {"/".join(kinds)}; '
                                              f'that reply sends {"/".join(sorted(own))}')
        # a chained read straight off a call: Call("verb", …).GetProperty("k")
        for m in re.finditer(r'\b(?:Call|TryCall)\(\s*"([a-z_.]+)"', src):
            j = src.index('(', m.start())
            inner = balanced(src, j, '(', ')')
            after = src[j + len(inner) + 2:j + len(inner) + 80]
            cm = re.match(r'\s*\.\s*GetProperty\(\s*"([A-Za-z0-9_.]+)"', after)
            if cm and m.group(1) in verbs and sch.types_of(verbs[m.group(1)]['result']) != {'any'}:
                counts['reply reads'] += 1
                if cm.group(1) not in sch.object_props(verbs[m.group(1)]['result']):
                    bad(fn, src, m.start(), f'reads `{cm.group(1)}` off `{m.group(1)}`\'s reply, which has no such field')

        # ---- compared values: Str(x, "k") == "v" / is "a" or "b" / is not ("a" or "b")
        for m in re.finditer(r'\b(?:Str|Prop)\(\s*(?:\w+(?:\.\w+)?\s*,\s*)?"([A-Za-z0-9_.]+)"\s*\)\s*(==|!=|is)\s*(not\s*)?(\(?\s*"[^"]*"(?:\s*or\s*"[^"]*")*\s*\)?)', src):
            name = m.group(1)
            if name not in sch.enums:
                continue
            for v in re.findall(r'"([^"]*)"', m.group(4)):
                counts['compares'] += 1
                if v and v not in sch.enums[name]:
                    bad(fn, src, m.start(), f'compares `{name}` with "{v}", which the player never sends '
                                            f'({", ".join(sorted(sch.enums[name]))})')

    for line in findings:
        print('FAIL ' + line)
    summary = ', '.join(f'{v} {k}' for k, v in counts.items())
    print(f'{"FAIL" if findings else "PASS"} adapter vs. {os.path.relpath(schema_path, ROOT)}: {summary} checked; '
          f'{len(findings)} finding(s)')
    return 1 if findings else 0


if __name__ == '__main__':
    sys.exit(main())
