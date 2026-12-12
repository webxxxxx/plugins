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
	'value',
	'indeterminate',
	'label',
	'tone',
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

var root = $.from_html(`<span class="wx-progress-value svelte-qx4l2z" data-progress-value=""> </span>`);
var root_1 = $.from_html(`<div class="wx-progress-head svelte-qx4l2z"><span class="wx-progress-label svelte-qx4l2z"> </span> <!></div>`);
var root_2 = $.from_html(`<div><!> <div class="wx-progress-track svelte-qx4l2z"><div class="wx-progress-fill svelte-qx4l2z" data-progress-fill=""></div></div></div>`);

export default function Progress($$anchor, $$props) {
	const /** 0–100；超出会被夹住，不确定模式下忽略。 */
	/** 不确定进度：不显示数值，带 aria-busy。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let value = $.prop($$props, 'value', 3, 0),
		indeterminate = $.prop($$props, 'indeterminate', 3, false),
		tone = $.prop($$props, 'tone', 3, "primary"),
		rest = $.rest_props($$props, rest_excludes);

	const labelId = `wx-progress-label-${instanceId}`;
	const percent = $.derived(() => Number.isFinite(value()) ? Math.min(100, Math.max(0, value())) : 0);
	const shown = $.derived(() => Math.round($.get(percent)));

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

	var div = root_2();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-progress',
			'data-tone': tone(),
			style: $.get(inlineStyle),
			role: 'progressbar',
			'aria-labelledby': $$props.label ? labelId : undefined,
			'aria-label': $$props.label ? undefined : "进度",
			'aria-valuemin': '0',
			'aria-valuemax': '100',
			'aria-valuenow': indeterminate() ? undefined : $.get(shown),
			'aria-valuetext': indeterminate() ? "进行中" : `${$.get(shown)}%`,
			'aria-busy': indeterminate() ? "true" : undefined,
			...$0,
			[$.CLASS]: { 'is-indeterminate': indeterminate() }
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-qx4l2z'
	);

	var node = $.child(div);

	{
		var consequent_1 = ($$anchor) => {
			var div_1 = root_1();
			var span = $.child(div_1);
			var text = $.only_child(span, true);
			var node_1 = $.sibling(span, 2);

			{
				var consequent = ($$anchor) => {
					var span_1 = root();
					var text_1 = $.only_child(span_1);

					$.template_effect(() => $.set_text(text_1, `${$.get(shown) ?? ''}%`));
					$.append($$anchor, span_1);
				};

				$.if(node_1, ($$render) => {
					if (!indeterminate()) $$render(consequent);
				});
			}

			$.reset(div_1);

			$.template_effect(() => {
				$.set_attribute(span, 'id', labelId);
				$.set_text(text, $$props.label);
			});

			$.append($$anchor, div_1);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent_1);
		});
	}

	var div_2 = $.sibling(node, 2);
	var div_3 = $.child(div_2);
	let styles;

	$.reset(div_2);
	$.reset(div);
	$.template_effect(() => styles = $.set_style(div_3, '', styles, { width: indeterminate() ? undefined : `${$.get(shown)}%` }));
	$.append($$anchor, div);
	$.pop();
}
