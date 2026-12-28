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
	'title',
	'description',
	'icon',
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

var root = $.from_html(`<span class="wx-empty-icon svelte-4a5rqn"><!></span>`);
var root_1 = $.from_html(`<h3 class="wx-empty-title svelte-4a5rqn"> </h3>`);
var root_2 = $.from_html(`<p class="wx-empty-description svelte-4a5rqn"> </p>`);
var root_3 = $.from_html(`<div class="wx-empty-action svelte-4a5rqn"><!></div>`);
var root_4 = $.from_html(`<section><!> <!> <!> <!></section>`);

export default function Empty($$anchor, $$props) {
	const /** 图标名；默认 inbox，传空串隐藏。 */
	/** 可选 CTA 槽位（通常是 Button）。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let title = $.prop($$props, 'title', 3, "暂无数据"),
		description = $.prop($$props, 'description', 3, ""),
		icon = $.prop($$props, 'icon', 3, "inbox"),
		rest = $.rest_props($$props, rest_excludes);

	const titleId = `wx-empty-title-${instanceId}`;
	const descriptionId = `wx-empty-description-${instanceId}`;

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

	var section = root_4();

	$.attribute_effect(
		section,
		($0) => ({
			...rest,
			class: 'wx-empty',
			role: 'group',
			'aria-labelledby': title() !== "" ? titleId : undefined,
			'aria-describedby': description() !== "" ? descriptionId : undefined,
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-4a5rqn'
	);

	var node = $.child(section);

	{
		var consequent = ($$anchor) => {
			var span = root();
			var node_1 = $.child(span);

			Icon(node_1, {
				get name() {
					return icon();
				},
				width: 40,
				height: 40,
				a11y: { hidden: true }
			});

			$.reset(span);
			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if (icon() !== "") $$render(consequent);
		});
	}

	var node_2 = $.sibling(node, 2);

	{
		var consequent_1 = ($$anchor) => {
			var h3 = root_1();
			var text = $.only_child(h3, true);

			$.template_effect(() => {
				$.set_attribute(h3, 'id', titleId);
				$.set_text(text, title());
			});

			$.append($$anchor, h3);
		};

		$.if(node_2, ($$render) => {
			if (title() !== "") $$render(consequent_1);
		});
	}

	var node_3 = $.sibling(node_2, 2);

	{
		var consequent_2 = ($$anchor) => {
			var p = root_2();
			var text_1 = $.only_child(p, true);

			$.template_effect(() => {
				$.set_attribute(p, 'id', descriptionId);
				$.set_text(text_1, description());
			});

			$.append($$anchor, p);
		};

		$.if(node_3, ($$render) => {
			if (description() !== "") $$render(consequent_2);
		});
	}

	var node_4 = $.sibling(node_3, 2);

	{
		var consequent_3 = ($$anchor) => {
			var div = root_3();
			var node_5 = $.child(div);

			$.snippet(node_5, () => $$props.action);
			$.reset(div);
			$.append($$anchor, div);
		};

		$.if(node_4, ($$render) => {
			if ($$props.action !== undefined) $$render(consequent_3);
		});
	}

	$.reset(section);
	$.append($$anchor, section);
	$.pop();
}
