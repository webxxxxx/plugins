import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import Icon from "webxui/components/Icon.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'status',
	'title',
	'description',
	'action',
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

var root = $.from_html(`<h3 class="wx-result-title svelte-1waemmx"> </h3>`);
var root_1 = $.from_html(`<p class="wx-result-description svelte-1waemmx"> </p>`);
var root_2 = $.from_html(`<div class="wx-result-action svelte-1waemmx"><!></div>`);
var root_3 = $.from_html(`<section><span class="wx-result-icon svelte-1waemmx"><!></span> <!> <!> <!></section>`);

export default function Result($$anchor, $$props) {
	$.push($$props, true);

	let status = $.prop($$props, 'status', 3, "info"),
		title = $.prop($$props, 'title', 3, ""),
		description = $.prop($$props, 'description', 3, ""),
		rest = $.rest_props($$props, rest_excludes);

	const icon = $.derived(() => status() === "success"
		? "check"
		: status() === "warning" ? "warning" : status() === "error" ? "close" : "info");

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

	var section = root_3();

	$.attribute_effect(
		section,
		($0) => ({
			...rest,
			class: 'wx-result',
			role: 'status',
			'data-status': status(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1waemmx'
	);

	var span = $.child(section);
	var node = $.child(span);

	Icon(node, {
		get name() {
			return $.get(icon);
		},
		width: 40,
		height: 40,
		a11y: { hidden: true }
	});

	$.reset(span);

	var node_1 = $.sibling(span, 2);

	{
		var consequent = ($$anchor) => {
			var h3 = root();
			var text = $.only_child(h3, true);

			$.template_effect(() => $.set_text(text, title()));
			$.append($$anchor, h3);
		};

		$.if(node_1, ($$render) => {
			if (title()) $$render(consequent);
		});
	}

	var node_2 = $.sibling(node_1, 2);

	{
		var consequent_1 = ($$anchor) => {
			var p = root_1();
			var text_1 = $.only_child(p, true);

			$.template_effect(() => $.set_text(text_1, description()));
			$.append($$anchor, p);
		};

		$.if(node_2, ($$render) => {
			if (description()) $$render(consequent_1);
		});
	}

	var node_3 = $.sibling(node_2, 2);

	{
		var consequent_2 = ($$anchor) => {
			var div = root_2();
			var node_4 = $.child(div);

			$.snippet(node_4, () => $$props.action);
			$.reset(div);
			$.append($$anchor, div);
		};

		$.if(node_3, ($$render) => {
			if ($$props.action !== undefined) $$render(consequent_2);
		});
	}

	$.reset(section);
	$.append($$anchor, section);
	$.pop();
}
