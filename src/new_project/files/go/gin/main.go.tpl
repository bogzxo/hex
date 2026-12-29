package main

import (
	"net/http"

	"github.com/gin-gonic/gin"
)

func main() {
	if err := routes().Run("localhost:8080"); err != nil {
		panic(err)
	}
}

func routes() *gin.Engine {
	router := gin.Default()
	router.GET("/", func(c *gin.Context) {
		c.String(http.StatusOK, "Hello, world!")
	})
	router.GET("/greetings/:name", greeting)
	return router
}

func greeting(c *gin.Context) {
	c.JSON(http.StatusOK, gin.H{"text": "Hello, " + c.Param("name") + "!"})
}
