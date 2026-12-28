import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { nextEnabledIndex } from "./roving.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'items',
	'mode',
	'openKeys',
	'panels',
	'panel',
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

var root = $.from_html(`<section class="wx-accordion-item svelte-g56ar2"><h3 class="wx-accordion-heading svelte-g56ar2"><button type="button" class="wx-accordion-trigger svelte-g56ar2"><span class="wx-accordion-title"> </span> <span class="wx-accordion-indicator svelte-g56ar2" aria-hidden="true"> </span></button></h3> <div class="wx-accordion-panel svelte-g56ar2" role="region"><!></div></section>`);
var root_1 = $.from_html(`<div></div>`);

export default function Accordion($$anchor, $$props) {
	const /** `{ key, title, child?, disabled? }[]`。 */
	/** 初始展开的 key；后续展开由组件本地维护。 */
	/** AOT 编译出的每个面板 snippet。 */
	/** 运行时按面板下标渲染（适配器传入）。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		mode = $.prop($$props, 'mode', 3, "single"),
		openKeys = $.prop($$props, 'openKeys', 19, () => []),
		rest = $.rest_props($$props, rest_excludes);

	const entries = $.derived(() => {
		if (!Array.isArray(items())) return [];

		return items().flatMap((entry, index) => {
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;
			const title = record.title ?? record.label;
			const key = typeof record.key === "string" && record.key !== "" ? record.key : String(index);

			return [
				{
					key,
					title: typeof title === "string" ? title : key,
					disabled: record.disabled === true
				}
			];
		});
	});

	let localOpen = $.state($.proxy([]));
	let initialized = false;

	// 初始只读一次 openKeys；后续展开/收起由组件本地维护。
	$.user_pre_effect(() => {
		if (initialized) return;

		initialized = true;
		$.set(localOpen, Array.isArray(openKeys()) ? openKeys().map(String) : [], true);
	});

	const enabled = $.derived(() => $.get(entries).flatMap((entry, index) => entry.disabled ? [] : [index]));

	function isOpen(index) {
		const item = $.get(entries)[index];

		return item !== undefined && $.get(localOpen).includes(item.key);
	}

	function toggle(index) {
		const item = $.get(entries)[index];

		if (item === undefined || item.disabled) return;

		let next;

		if ($.get(localOpen).includes(item.key)) {
			next = $.get(localOpen).filter((key) => key !== item.key);
		} else if (mode() === "single") {
			next = [item.key];
		} else {
			next = [...$.get(localOpen), item.key];
		}

		$.set(localOpen, next, true);
		$$props.actions?.change?.({ openKeys: next });
	}

	function headerId(index) {
		return `wx-accordion-header-${instanceId}-${index}`;
	}

	function panelId(index) {
		return `wx-accordion-panel-${instanceId}-${index}`;
	}

	function focusHeader(index) {
		document.getElementById(headerId(index))?.focus();
	}

	function onHeaderKeydown(event, index) {
		const next = nextEnabledIndex($.get(enabled), index, event.key);

		if (next === undefined) return;

		event.preventDefault();
		focusHeader(next);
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

	var div = root_1();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-accordion',
			'data-accordion-mode': mode(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-g56ar2'
	);

	$.each(div, 23, () => $.get(entries), (item) => item.key, ($$anchor, item, index) => {
		var section = root();
		var h3 = $.child(section);
		var button = $.child(h3);
		var span = $.child(button);
		var text = $.only_child(span, true);
		var span_1 = $.sibling(span, 2);
		var text_1 = $.only_child(span_1, true);

		$.reset(button);
		$.reset(h3);

		var div_1 = $.sibling(h3, 2);
		var node = $.child(div_1);

		{
			var consequent = ($$anchor) => {
				var fragment = $.comment();
				var node_1 = $.first_child(fragment);

				$.snippet(node_1, () => $$props.panels[$.get(index)]);
				$.append($$anchor, fragment);
			};

			var alternate = ($$anchor) => {
				var fragment_1 = $.comment();
				var node_2 = $.first_child(fragment_1);

				$.snippet(node_2, () => $$props.panel ?? $.noop, () => $.get(index));
				$.append($$anchor, fragment_1);
			};

			$.if(node, ($$render) => {
				if ($$props.panels?.[$.get(index)] !== undefined) $$render(consequent); else $$render(alternate, -1);
			});
		}

		$.reset(div_1);
		$.reset(section);

		$.template_effect(
			($0, $1, $2, $3, $4, $5, $6, $7) => {
				$.set_attribute(section, 'data-accordion-key', $.get(item).key);
				$.set_attribute(section, 'data-open', $0);
				$.set_attribute(button, 'id', $1);
				$.set_attribute(button, 'aria-expanded', $2);
				$.set_attribute(button, 'aria-controls', $3);
				button.disabled = $.get(item).disabled;
				$.set_attribute(button, 'data-accordion-index', $.get(index));
				$.set_text(text, $.get(item).title);
				$.set_text(text_1, $4);
				$.set_attribute(div_1, 'id', $5);
				$.set_attribute(div_1, 'aria-labelledby', $6);
				$.set_attribute(div_1, 'hidden', $7);
			},
			[
				() => isOpen($.get(index)),
				() => headerId($.get(index)),
				() => isOpen($.get(index)),
				() => panelId($.get(index)),
				() => isOpen($.get(index)) ? "−" : "+",
				() => panelId($.get(index)),
				() => headerId($.get(index)),
				() => !isOpen($.get(index))
			]
		);

		$.delegated('click', button, () => toggle($.get(index)));
		$.delegated('keydown', button, (event) => onHeaderKeydown(event, $.get(index)));
		$.append($$anchor, section);
	});

	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
