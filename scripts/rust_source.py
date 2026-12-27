"""Tokens and cfg(test) item filtering shared by Rust source checks."""

import re


TOKEN = re.compile(r'''//[^\n]*|/\*[\s\S]*?\*/|(?:br|r)(?P<h>\#*)"[\s\S]*?"(?P=h)|b?"(?:\\[\s\S]|[^"\\])*"|b?'(?:\\[^\n]|[^'\\\n])'|\b[A-Za-z_][A-Za-z_0-9]*\b|::|[^\s]''')
def tokens(source):
    # Rust permits nested block comments. Remove them before the token regex.
    cursor = 0
    result = []
    while cursor < len(source):
        match = TOKEN.match(source, cursor)
        if not match:
            cursor += 1
            continue
        value = match.group()
        if value.startswith('/*'):
            depth, end = 1, match.start() + 2
            while depth and end < len(source):
                if source.startswith('/*', end): depth += 1; end += 2
                elif source.startswith('*/', end): depth -= 1; end += 2
                else: end += 1
            if depth: raise ValueError('unterminated Rust comment')
            cursor = end
            continue
        cursor = match.end()
        if not value.startswith('//'): result.append(value)
    return result


def balanced_end(ts, start, opening, closing):
    depth = 0
    for i in range(start, len(ts)):
        if ts[i] == opening: depth += 1
        elif ts[i] == closing:
            depth -= 1
            if not depth: return i + 1
    raise ValueError('unbalanced Rust item')


def field_end(ts, start):
    depth = 0
    for i in range(start, len(ts)):
        if ts[i] in ('(', '[', '<', '{'): depth += 1
        elif ts[i] in (')', ']', '>', '}'):
            if depth == 0: return i
            depth -= 1
        elif ts[i] == ',' and depth == 0: return i+1
    raise ValueError('unterminated Rust field')


def production(ts):
    result, i = [], 0
    while i < len(ts):
        if ts[i:i+2] == ['#', '[']:
            end = balanced_end(ts, i+1, '[', ']')
            attribute = ''.join(ts[i:end])
            if attribute == '#[cfg(test)]':
                i = end
                while ts[i:i+2] == ['#', '[']: i = balanced_end(ts, i+1, '[', ']')
                field = i
                if ts[field:field+1] == ['pub']:
                    field += 1
                    if ts[field:field+1] == ['(']: field = balanced_end(ts, field, '(', ')')
                if ts[field+1:field+2] == [':']:
                    i = field_end(ts, field+2)
                    continue
                while i < len(ts) and ts[i] not in (';', '{'): i += 1
                i = balanced_end(ts, i, '{', '}') if i < len(ts) and ts[i] == '{' else i+1
                continue
        result.append(ts[i]); i += 1
    return result
