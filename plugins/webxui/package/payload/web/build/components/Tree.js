import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { untrack } from "svelte";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'nodes',
	'selected',
	'expandedKeys',
	'actions',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<button type="button" class="wx-tree-toggle svelte-70xwa4" tabindex="-1"> </button>`);
var root_1 = $.from_html(`<span class="wx-tree-spacer svelte-70xwa4" aria-hidden="true"></span>`);
var root_2 = $.from_html(`<div role="treeitem"><!> <span class="wx-tree-label"> </span></div>`);
var root_3 = $.from_html(`<div></div>`);

export default function Tree($$anchor, $$props) {
	const id = $.props_id();

	$.push($$props, true);

	let nodes = $.prop($$props, 'nodes', 19, () => []),
		selected = $.prop($$props, 'selected', 15, ""),
		expandedKeys = $.prop($$props, 'expandedKeys', 19, () => []),
		rest = $.rest_props($$props, rest_excludes);

	let expanded = $.state($.proxy(untrack(() => new Set(Array.isArray(expandedKeys()) ? expandedKeys().map(String) : []))));

	function normalize(input) {
		if (!Array.isArray(input)) return [];

		return input.flatMap((entry, index) => {
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;
			const key = typeof record.key === "string" && record.key !== "" ? record.key : String(index);
			const children = normalize(record.children);

			return [
				{
					key,
					label: typeof record.label === "string" ? record.label : key,
					disabled: record.disabled === true,
					children
				}
			];
		});
	}

	const tree = $.derived(() => normalize(nodes()));

	const flat = $.derived(() => {
		const rows = [];

		const visit = (list, depth, parentKey) => {
			for (const node of list) {
				rows.push({
					key: node.key,
					label: node.label,
					depth,
					...parentKey === undefined ? {} : { parentKey },
					hasChildren: node.children.length > 0,
					disabled: node.disabled
				});

				if (node.children.length > 0 && $.get(expanded).has(node.key)) {
					visit(node.children, depth + 1, node.key);
				}
			}
		};

		visit($.get(tree), 0);

		return rows;
	});

	function focusRow(key) {
		document.getElementById(`wx-tree-${id}-${key}`)?.focus();
	}

	function toggle(key) {
		const next = new Set($.get(expanded));

		if (next.has(key)) next.delete(key); else next.add(key);

		$.set(expanded, next, true);
	}

	function select(node) {
		if (node.disabled) return;

		selected(node.key);
		$$props.actions?.change?.({ key: node.key });
	}

	function onKeydown(event, node, index) {
		if (event.key === "Enter" || event.key === " ") {
			event.preventDefault();
			select(node);

			return;
		}

		if (event.key === "ArrowRight" && node.hasChildren) {
			event.preventDefault();

			if (!$.get(expanded).has(node.key)) toggle(node.key); else {
				const child = $.get(flat)[index + 1];

				if (child !== undefined) focusRow(child.key);
			}

			return;
		}

		if (event.key === "ArrowLeft") {
			event.preventDefault();

			if ($.get(expanded).has(node.key)) toggle(node.key); else if (node.parentKey !== undefined) focusRow(node.parentKey);

			return;
		}

		if (event.key === "ArrowDown" || event.key === "ArrowUp") {
			event.preventDefault();

			const next = event.key === "ArrowDown" ? $.get(flat)[index + 1] : $.get(flat)[index - 1];

			if (next !== undefined) focusRow(next.key);
		}
	}

	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
		boxStyleOf({
			width: $$props.width,
			height: $$props.height,
			minWidth: $$props.minWidth,
			minHeight: $$props.minHeight,
			maxWidth: $$props.maxWidth,
			maxHeight: $$props.maxHeight
		}),
		flexItemStyleOf({
			grow: $$props.grow,
			shrink: $$props.shrink,
			basis: $$props.basis,
			alignSelf: $$props.alignSelf,
			order: $$props.order,
			widthPercent: $$props.widthPercent,
			heightPercent: $$props.heightPercent
		})
	));

	var div = root_3();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-tree',
			role: 'tree',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-70xwa4'
	);

	$.each(div, 23, () => $.get(flat), (node) => node.key, ($$anchor, node, index) => {
		var div_1 = root_2();
		let classes;
		let styles;
		var node_1 = $.child(div_1);

		{
			var consequent = ($$anchor) => {
				var button = root();
				var text = $.only_child(button, true);

				$.template_effect(
					($0, $1) => {
						$.set_attribute(button, 'aria-label', $0);
						$.set_text(text, $1);
					},
					[
						() => $.get(expanded).has($.get(node).key) ? "折叠" : "展开",
						() => $.get(expanded).has($.get(node).key) ? "▾" : "▸"
					]
				);

				$.delegated('click', button, (event) => {
					event.stopPropagation();
					toggle($.get(node).key);
				});

				$.append($$anchor, button);
			};

			var alternate = ($$anchor) => {
				var span = root_1();

				$.append($$anchor, span);
			};

			$.if(node_1, ($$render) => {
				if ($.get(node).hasChildren) $$render(consequent); else $$render(alternate, -1);
			});
		}

		var span_1 = $.sibling(node_1, 2);
		var text_1 = $.only_child(span_1, true);

		$.reset(div_1);

		$.template_effect(
			($0) => {
				$.set_attribute(div_1, 'id', `wx-tree-${id}-${$.get(node).key}`);

				classes = $.set_class(div_1, 1, 'wx-tree-row svelte-70xwa4', null, classes, {
					'is-selected': $.get(node).key === selected(),
					'is-disabled': $.get(node).disabled
				});

				$.set_attribute(div_1, 'aria-selected', $.get(node).key === selected());
				$.set_attribute(div_1, 'aria-expanded', $0);
				$.set_attribute(div_1, 'aria-level', $.get(node).depth + 1);
				$.set_attribute(div_1, 'tabindex', $.get(node).key === selected() || selected() === "" && $.get(index) === 0 ? 0 : -1);
				$.set_attribute(div_1, 'data-tree-key', $.get(node).key);
				styles = $.set_style(div_1, '', styles, { 'padding-left': `${$.get(node).depth * 16 + 8}px` });
				$.set_text(text_1, $.get(node).label);
			},
			[
				() => $.get(node).hasChildren ? $.get(expanded).has($.get(node).key) : undefined
			]
		);

		$.delegated('click', div_1, () => select($.get(node)));
		$.delegated('keydown', div_1, (event) => onKeydown(event, $.get(node), $.get(index)));
		$.append($$anchor, div_1);
	});

	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
