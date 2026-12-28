import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'items',
	'columns',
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

var root = $.from_html(`<div class="wx-descriptions-item svelte-11w3bxv"><dt class="svelte-11w3bxv"> </dt> <dd class="svelte-11w3bxv"> </dd></div>`);
var root_1 = $.from_html(`<dl></dl>`);

export default function Descriptions($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		columns = $.prop($$props, 'columns', 3, 2),
		rest = $.rest_props($$props, rest_excludes);

	const entries = $.derived(() => {
		if (!Array.isArray(items())) return [];

		return items().flatMap((item) => {
			if (typeof item !== "object" || item === null) return [];

			const record = item;

			return [
				{
					label: typeof record.label === "string" ? record.label : "",
					value: record.value === undefined || record.value === null ? "" : String(record.value),
					span: typeof record.span === "number" && record.span > 1 ? Math.trunc(record.span) : 1
				}
			];
		});
	});

	const count = $.derived(() => Number.isFinite(columns()) && columns() > 0 ? Math.min(6, Math.trunc(columns())) : 2);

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

	var dl = root_1();

	$.attribute_effect(
		dl,
		($0) => ({
			...rest,
			class: 'wx-descriptions',
			style: $.get(inlineStyle),
			...$0,
			[$.STYLE]: { '--descriptions-columns': $.get(count) }
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-11w3bxv'
	);

	$.each(dl, 21, () => $.get(entries), $.index, ($$anchor, item) => {
		var div = root();
		let styles;
		var dt = $.child(div);
		var text = $.only_child(dt, true);
		var dd = $.sibling(dt, 2);
		var text_1 = $.only_child(dd, true);

		$.reset(div);

		$.template_effect(
			($0) => {
				styles = $.set_style(div, '', styles, { 'grid-column': $0 });
				$.set_text(text, $.get(item).label);
				$.set_text(text_1, $.get(item).value);
			},
			[() => `span ${Math.min($.get(item).span, $.get(count))}`]
		);

		$.append($$anchor, div);
	});

	$.reset(dl);
	$.append($$anchor, dl);
	$.pop();
}
