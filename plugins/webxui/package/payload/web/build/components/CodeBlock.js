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
	'code',
	'language',
	'wrap',
	'maxHeight',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<div class="wx-code-head svelte-i5yqvq"><span class="wx-code-language svelte-i5yqvq"> </span></div>`);
var root_1 = $.from_html(`<div><!> <pre><code class="svelte-i5yqvq"> </code></pre></div>`);

export default function CodeBlock($$anchor, $$props) {
	$.push($$props, true);

	let code = $.prop($$props, 'code', 3, ""),
		wrap = $.prop($$props, 'wrap', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	const limit = $.derived(() => typeof $$props.maxHeight === "number" && Number.isFinite($$props.maxHeight) && $$props.maxHeight > 0 ? `${Math.trunc($$props.maxHeight)}px` : undefined);

	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
		boxStyleOf({
			width: $$props.width,
			height: $$props.height,
			minWidth: $$props.minWidth,
			minHeight: $$props.minHeight,
			maxWidth: $$props.maxWidth,
			maxHeight: $.get(limit) === undefined ? undefined : $$props.maxHeight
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
			class: 'wx-code-block',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-i5yqvq'
	);

	var node = $.child(div);

	{
		var consequent = ($$anchor) => {
			var div_1 = root();
			var span = $.child(div_1);
			var text = $.only_child(span, true);

			$.reset(div_1);
			$.template_effect(() => $.set_text(text, $$props.language));
			$.append($$anchor, div_1);
		};

		$.if(node, ($$render) => {
			if ($$props.language !== undefined && $$props.language !== "") $$render(consequent);
		});
	}

	var pre = $.sibling(node, 2);
	let classes;
	let styles;
	var code_1 = $.child(pre);
	var text_1 = $.only_child(code_1, true);

	$.reset(pre);
	$.reset(div);

	$.template_effect(() => {
		classes = $.set_class(pre, 1, 'wx-code-pre svelte-i5yqvq', null, classes, { 'is-wrap': wrap() });
		styles = $.set_style(pre, '', styles, { 'max-height': $.get(limit) });
		$.set_text(text_1, code());
	});

	$.append($$anchor, div);
	$.pop();
}
