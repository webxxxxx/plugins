export default {
  "heading": "服务概览",
  "showHealth": true,
  "series": [
    {
      "label": "svcd",
      "value": 42
    },
    {
      "label": "plugin",
      "value": 28
    }
  ],
  "services": [
    {
      "name": "svcd",
      "status": "healthy",
      "enabled": true
    },
    {
      "name": "plugin",
      "status": "degraded",
      "enabled": false
    }
  ]
};
